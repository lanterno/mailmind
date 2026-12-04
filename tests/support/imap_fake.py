"""The fake IMAP server alone, for `just test-dovecot` to hold it to the cases Dovecot is held to.

It starts tests/fakes/imap_server.py on a loopback port with the two fictional users Dovecot is given
(tests/support/dovecot/users), each with a plain account's folders and no mail, and prints where it listens. With a
command, it runs that with the variables core/crates/mm-imap/tests/real_server.rs reads set to name the fake, and exits
as the command did; with none, it serves until Ctrl-C.

    python tests/support/imap_fake.py [command ...]
"""
import os
import subprocess
import sys
import tempfile
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
TESTS = os.path.dirname(HERE)
sys.path[:0] = [TESTS]

from fakes.imap_server import FakeIMAPServer       # noqa: E402

USERS = os.path.join(HERE, "dovecot", "users")


def users():
    """(user, password) for each line of Dovecot's passwd-file: `user:{PLAIN}password`."""
    with open(USERS) as f:
        return [tuple(line.strip().split(":{PLAIN}", 1)) for line in f if line.strip()]


def main(command):
    (user, password), (other, other_password) = users()
    with FakeIMAPServer() as srv, tempfile.TemporaryDirectory(prefix="mailmind-imap-fake-") as tmp:
        srv.add_account(user, password)
        srv.add_account(other, other_password)
        cert = os.path.join(tmp, "cert.pem")
        with open(cert, "w") as f:
            f.write(srv.cert_pem)
        print(f"the fake IMAP server listens on 127.0.0.1:{srv.port} (STARTTLS)", flush=True)
        if not command:
            try:
                threading.Event().wait()
            except KeyboardInterrupt:
                return 0
        told = {"HOST": "127.0.0.1", "PORT": str(srv.port), "TLS": "starttls", "CERT": cert, "USER": user,
                "PASSWORD": password, "OTHER_USER": other, "OTHER_PASSWORD": other_password}
        env = dict(os.environ, **{f"MAILMIND_TEST_IMAP_{name}": value for name, value in told.items()})
        return subprocess.run(command, env=env).returncode


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
