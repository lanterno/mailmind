"""A tripwire for the test process: no test may touch the owner's mail data or the Bridge password
file, reach past this machine or a model server that may run on it, or start a credential helper or the claude CLI.

conftest.py installs it before any test runs. Python audit hooks see every
open(), sqlite3.connect(), SQLCipher's connect, rename, delete, socket connect, DNS lookup and process start in the
process, so a path a fixture forgot to redirect fails the test instead of reading or
writing real mail. Each refusal raises, so the access never happens, and is recorded, so a caller
that swallows the exception still fails the test (see the autouse fixture in conftest.py).
A hook can't be removed, which is the point. A process whose record no test reads installs
it `loud`, so each refusal is also said on standard error as it happens, swallowed or not.

It also makes the stand-in for the login Keychain (fake_keychain.py, `KEYCHAIN`): the fakes keep the world's
passwords there, and a server a test starts reads them from the file MAILMIND_TEST_KEYCHAIN names (mm-served has a
tripwire and a stand-in of its own, in Rust), so nothing reaches the real one.

One gap: socket.connect() given a host *name* resolves it in C before its audit event fires.
imaplib, smtplib and urllib all resolve through socket.getaddrinfo first, which is checked.
"""
import fnmatch
import ipaddress
import os
import re
import sys
import threading
import urllib.parse

ROOT = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
# Where the owner's data may live: the repo root, and any directory MAILMIND_HOME named when the
# tests started (protect() adds it; conftest takes the variable out of the environment).
_data_dirs = {ROOT.lower()}

# The owner's data at the repo root (CLAUDE.md, "Nothing personal is committed"), and the temp
# files config.save, the saved views and the snippets write beside it.
PRIVATE = ("mailmind.db", "mailmind.db-*", "mailmind.config.json*", "mailmind_rules.json",
           "mailmind_views.json", "mailmind_snippets.json", "*.jsonl", "*.sqlite", "*.db-journal", ".cfg-*.tmp", ".views-*.tmp",
           ".snippets-*.tmp",
           "mailmind.log", "mailmind.log.*")
# The owner's secrets kept in a file: the Proton Bridge's password, the last place MailMind looks for it.
SECRET_FILES = {os.path.realpath(os.path.expanduser("~/.config/mailmind/proton_bridge_pass")).lower()}
# A real AI call, a 1Password read and a Keychain read.
PROGRAMS = ("claude", "op", "security")
# The ports the model servers a person may run on this machine listen on (providers.LOCAL_SERVERS: Ollama, LM Studio,
# llama.cpp, vLLM, Jan, GPT4All), on loopback or anywhere: a test asks a model server only through a fake on a port of its own.
MODEL_SERVER_PORTS = frozenset({11434, 1234, 8080, 8000, 1337, 4891})

# What a developer exported that conftest.py leaves for the tests, of MailMind's variables and the AI provider's: the
# modes the whole suite is meant to pass under either way, so `MAILMIND_WARM_FOLDERS=1` runs it with warm folders, the
# `just test-stalwart` names (MAILMIND_STALWART_*, support/stalwart.py) and the two CI's install job sets
# (tests/install). These are the harness's to name and no server's to read: an install's are named one by one, as
# MAILMIND_INSTALL_KEY_FILE is a server's and shares their prefix.
KEPT_MODES = frozenset({"MAILMIND_POOL", "MAILMIND_WARM_FOLDERS"})
KEPT_HARNESS = frozenset({"MAILMIND_INSTALL", "MAILMIND_INSTALL_ADMIN_FILE"})
KEPT_HARNESS_PREFIX = "MAILMIND_STALWART_"
PROVIDER_VARIABLES = ("ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL")


def scrubbed(name):
    """Whether conftest.py takes the variable `name` a developer exported out of the tests' environment."""
    if not (name.startswith("MAILMIND_") or name in PROVIDER_VARIABLES):
        return False
    return not (name in KEPT_MODES or name in KEPT_HARNESS or name.startswith(KEPT_HARNESS_PREFIX))


violations = []
_loud = False                                           # say each refusal on standard error too (install's `loud`)
_busy = threading.local()
KEYCHAIN = None                                         # the stand-in for the login Keychain, once installed


class Tripwire(PermissionError):
    pass


def _private(path):
    if isinstance(path, int):
        return False                                    # a file descriptor, already open
    try:
        p = os.fsdecode(os.fspath(path))
    except TypeError:
        return False
    if p.startswith("file:"):                           # an sqlite URI
        p = urllib.parse.unquote(p[5:].split("?", 1)[0])
    if not p or p == ":memory:":
        return False
    full = os.path.realpath(os.path.abspath(p))
    if full.lower() in SECRET_FILES:
        return True
    d, name = os.path.split(full)
    return d.lower() in _data_dirs and any(fnmatch.fnmatchcase(name.lower(), pat) for pat in PRIVATE)


# Where each file call's audit event carries its path and the directory descriptor that path is relative to, by
# position: a name given with `dir_fd` (as shutil.rmtree gives each entry) is under that directory, not the working one.
_AT = {"os.remove": ((0, 1),), "os.rename": ((0, 2), (1, 3)), "os.chmod": ((0, 2),), "os.utime": ((0, 3),),
       "os.truncate": ((0, None),)}


def _at(path, dir_fd):
    """`path` as the call names it: relative to `dir_fd`'s directory when it has one, else as it is. An event names a
    call given no directory with -1, which no descriptor is."""
    if not isinstance(dir_fd, int) or dir_fd < 0 or not isinstance(path, (str, bytes, os.PathLike)):
        return path
    p = os.fsdecode(os.fspath(path))
    if os.path.isabs(p):
        return p
    try:
        if sys.platform == "darwin":
            import fcntl
            d = os.fsdecode(fcntl.fcntl(dir_fd, fcntl.F_GETPATH, bytes(1024)).split(b"\0", 1)[0])
        else:
            d = os.readlink(f"/proc/self/fd/{dir_fd}")
    except (OSError, ValueError):
        return path                                     # a directory it can't name is judged as the name alone
    return os.path.join(d, p)


def protect(directory):
    """Guard the data files in `directory` as those at the repo root are."""
    _data_dirs.add(os.path.realpath(os.path.abspath(os.path.expanduser(directory))).lower())


def _remote(host):
    if host is None:
        return False
    if isinstance(host, bytes):
        host = host.decode("ascii", "replace")
    host = str(host).strip().lower()
    if host in ("", "localhost"):
        return False
    try:
        return not ipaddress.ip_address(host.split("%", 1)[0]).is_loopback
    except ValueError:
        return True                                     # a name other than localhost


def _model_server(address):
    """Whether a socket address names a model server's port (MODEL_SERVER_PORTS), on whatever host."""
    return len(address) > 1 and address[1] in MODEL_SERVER_PORTS


_SHELLS = ("sh", "bash", "zsh", "dash")


def _shell_programs(script):
    """The first word of each command in a shell script, roughly."""
    return [seg.split()[0] for seg in re.split(r"[;&|\n()]+", script) if seg.split()]


def _program(executable, args):
    """Which blocked program a process start would run, if any. Only the program itself counts
    (and, for `sh -c`, each command's first word), never its arguments."""
    if isinstance(args, (str, bytes, os.PathLike)):
        args = [args]
    args = [os.fsdecode(a) for a in (args or [])]
    first = os.fsdecode(executable) if executable else (args[0] if args else "")
    names = [first]
    if os.path.basename(first) in _SHELLS and "-c" in args[1:]:
        i = args.index("-c", 1)
        names += _shell_programs(args[i + 1] if i + 1 < len(args) else "")
    return next((os.path.basename(n) for n in names if os.path.basename(n) in PROGRAMS), None)


def _refuse(what):
    violations.append(what)
    if _loud:                                           # one write, so threads refused at once keep a line each
        sys.stderr.write(f"Tripwire: {what}\n")
        sys.stderr.flush()
    raise Tripwire(f"test tripwire: {what}")


def _hook(event, args):
    if getattr(_busy, "on", False):
        return
    _busy.on = True
    try:
        if event == "open" and _private(args[0]):
            _refuse(f"open {args[0]!r}")
        elif event == "sqlite3.connect" and _private(args[0]):
            _refuse(f"sqlite3.connect {args[0]!r}")
        elif event in _AT and any(
                _private(_at(args[i], args[j] if j is not None and j < len(args) else None))
                for i, j in _AT[event] if i < len(args) and isinstance(args[i], (str, bytes, os.PathLike))):
            _refuse(f"{event} {args[:2]!r}")
        elif event == "socket.connect" and isinstance(args[1], tuple) and (_remote(args[1][0]) or _model_server(args[1])):
            _refuse(f"connect to {args[1]!r}")
        elif event in ("socket.getaddrinfo", "socket.gethostbyname", "socket.gethostbyname_ex") \
                and _remote(args[0]):
            _refuse(f"DNS lookup of {args[0]!r}")
        elif event == "subprocess.Popen":
            prog = _program(args[0], args[1])
            if prog:
                _refuse(f"start {prog}")
        elif event == "os.system":
            prog = next((n for n in _shell_programs(os.fsdecode(args[0])) if os.path.basename(n) in PROGRAMS), None)
            if prog:
                _refuse(f"start {prog}")
    finally:
        _busy.on = False


_installed = False


def install(*, loud=False):
    """The tripwire, once a process. `loud` also says each refusal on standard error as "Tripwire: ...", for a process
    whose `violations` no test reads, so one the code under it swallows still shows in what it prints."""
    global _installed, _loud
    _loud = _loud or loud
    if not _installed:
        sys.addaudithook(_hook)
        _guard_the_driver()
        _stand_in_for_the_keychain()
        _installed = True


def _stand_in_for_the_keychain():
    """The stand-in every secret of a test's goes to, in this process: the fakes keep the accounts' passwords in it, and
    a server the test starts shares it through its file."""
    global KEYCHAIN
    from fake_keychain import FakeKeychain
    KEYCHAIN = FakeKeychain()


def _guard_the_driver():
    """SQLCipher's driver (the database a test opens, support/stored.py) raises no audit event when it connects, so its
    connect is wrapped instead: a database the tripwire guards is refused there too."""
    from sqlcipher3 import dbapi2
    real = dbapi2.connect

    def connect(database, *args, **kwargs):
        where = os.fsdecode(database) if isinstance(database, (str, bytes, os.PathLike)) else database
        if isinstance(where, str) and _private(where):
            _refuse(f"sqlcipher3.connect {where!r}")
        return real(database, *args, **kwargs)
    dbapi2.connect = connect
