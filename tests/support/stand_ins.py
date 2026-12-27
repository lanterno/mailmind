"""Programs in place of the ones deploy/'s scripts run, each a script in a folder first on PATH (tests/install)."""
import shutil

# openssl: a certificate on 443 for any name, or none when CADDY_DOWN=1, and a relay (relay.example.test) that answers
# with its own, or doesn't when RELAY_DOWN=1; how the relay was asked is written down in $HOME/calls. The real one
# answers whatever else it is asked, as the scripts make their secrets with it.
OPENSSL = """#!/usr/bin/env bash
case "$1" in
  s_client)
    case "$*" in
      *127.0.0.1:443*) [ "${{CADDY_DOWN:-0}}" = 1 ] || echo 'a certificate' ;;
      *relay.example.test*) printf 'openssl %s\n' "$*" >> "$HOME/calls"; exit "${{RELAY_DOWN:-0}}" ;;
    esac ;;
  x509) cat ;;
  *) exec {openssl} "$@" ;;
esac
"""


def program(path, text):
    """An executable at `path`, reading `text`."""
    path.write_text(text)
    path.chmod(0o755)


def caddy(folder):
    """What a script asks Caddy's port with, in `folder`: openssl, and timeout, which a Mac hasn't."""
    program(folder / "openssl", OPENSSL.format(openssl=shutil.which("openssl")))
    program(folder / "timeout", '#!/usr/bin/env bash\nshift\nexec "$@"\n')
