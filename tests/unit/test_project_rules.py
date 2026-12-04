"""CLAUDE.md's rules that a change can break without noticing, held over the sources (test-strategy.md section 6,
"Project rules as lints"). Each reads the Rust core as it stands, by its text with the tests cut off, and names every
place that breaks the rule."""
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[2]
CRATES = ROOT / "core" / "crates"


def rust_sources(crate=None):
    """Each crate's own sources, as (path, text) with its tests cut off: a tests.rs, a tests/ folder, and everything from
    a file's `#[cfg(test)]` on."""
    for path in sorted((CRATES / crate if crate else CRATES).glob("**/src/**/*.rs")):
        if path.name == "tests.rs" or "tests" in path.relative_to(CRATES).parts[2:]:
            continue
        text = path.read_text(encoding="utf-8")
        yield path, text.split("#[cfg(test)]", 1)[0]


def where(path, line):
    return f"{path.relative_to(ROOT)}:{line}"


def literals(line):
    """The string literals a line of Rust holds."""
    return re.findall(r'"((?:[^"\\]|\\.)*)"', line)


# ── never a bulk EXPUNGE ────────────────────────────────────────────────

def test_every_expunge_names_the_messages_it_removes():
    """A bare EXPUNGE removes every message marked \\Deleted in the folder, a person's own marks among them; MailMind
    removes only the copies it moved, by UID."""
    bare = []
    for path, text in rust_sources("mm-imap"):
        for n, line in enumerate(text.splitlines(), 1):
            for literal in literals(line):
                if re.search(r"\bEXPUNGE\b", literal) and "UID EXPUNGE" not in literal \
                        and not line.lstrip().startswith("const CHANGES"):     # the untagged answer's name, heard
                    bare.append(where(path, n))
    assert bare == []


# ── a folder is quoted only by the one function that may ───────────────

def test_no_value_is_wrapped_in_quotes_by_hand_but_in_the_imap_quoting():
    """`format!("\\"{folder}\\"")` puts a folder name on an IMAP line unchecked: a quote or a line break in it ends the
    string or the command. Folder names go through `list::mailbox_arg` and other values through `imap_quote`, and the
    session's `quote`."""
    by_hand = []
    for path, text in rust_sources("mm-imap"):
        function = ""
        for n, line in enumerate(text.splitlines(), 1):
            named = re.search(r"\bfn (\w+)", line)
            function = named.group(1) if named else function
            if re.search(r'format!\(\s*"\\"\{', line) and (path.name, function) not in RUST_QUOTING:
                by_hand.append(where(path, n))
    assert sorted(set(by_hand)) == []


# The Rust core's quoting: a folder name as LIST gave it, a value escaped, and the session's login words.
RUST_QUOTING = {("list.rs", "mailbox_arg"), ("names.rs", "imap_quote"), ("session.rs", "quote")}


# ── the environment is read in one place ────────────────────────────────

# A program's own main reads the database key it is handed (core/CLAUDE.md, "Keys"); the server reads the rest in
# `environment`.
RUST_READERS = {"mm-server/src/environment.rs", "mm-daemon/src/main.rs", "mm-fixtures/src/main.rs"}


def test_only_the_rust_servers_environment_module_and_a_programs_main_read_a_variable():
    readers = []
    for path, text in rust_sources():
        if str(path.relative_to(CRATES)) in RUST_READERS:
            continue
        for n, line in enumerate(text.splitlines(), 1):
            if re.search(r"\benv::(var|vars|var_os|vars_os|set_var|remove_var)\b", line):
                readers.append(where(path, n))
    assert readers == []


# ── the checks see what they mean to ────────────────────────────────────

def test_the_checks_read_the_code_they_hold():
    """Each check above reads something: a rule over an empty tree would pass for nothing."""
    assert sum(1 for _ in rust_sources("mm-imap")) > 5
    assert sum(1 for _ in rust_sources()) > 200
    assert all((CRATES / reader).is_file() for reader in RUST_READERS)
    expunges = sum(1 for _, text in rust_sources("mm-imap") for line in text.splitlines()
                   for literal in literals(line) if "UID EXPUNGE" in literal)
    assert expunges >= 1
    quoting = {(path.name, name) for path, text in rust_sources("mm-imap") for name in re.findall(r"\bfn (\w+)", text)}
    assert RUST_QUOTING <= quoting
