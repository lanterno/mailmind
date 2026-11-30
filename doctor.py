"""End-to-end connectivity check for every configured account — stdlib only.

`config.py check` answers one question: does the credential RESOLVE? That is a
local question, and it is the cheap half. It cannot tell you the IMAP port moved,
that the Bridge is not listening, or that SMTP AUTH is refused — which is exactly
the gap that turns a broken account into a manual investigation.

This walks the whole path per account and names the stage that fails:

    TCP  -> IMAP host:port          is anything listening at all?
    cred -> resolves                is a credential available locally?
    IMAP -> STARTTLS + LOGIN + LIST does the server accept it?
    TCP  -> SMTP host:port          is anything listening at all?
    SMTP -> STARTTLS + AUTH         does the server accept it for sending?

Strictly read-only: it lists folders, authenticates, and quits. No mail is sent,
no mailbox is modified, nothing is written to disk. Failures are reported through
mailerrors, so a stage never prints a password or a server banner.

Usage:
  python3 doctor.py              # every enabled account
  python3 doctor.py you@x.com    # just one
"""
import sys
import os
import socket

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import config
import accounts
import smtpsend
import mailerrors

OK, BAD, SKIP = "  ok  ", " FAIL ", "  --  "
_TIMEOUT = 10


def _stage(label, fn):
    """Run one stage. Returns True on success; prints a scrubbed reason on failure."""
    try:
        detail = fn()
        print(f"{OK}{label}" + (f" — {detail}" if detail else ""))
        return True
    except Exception as e:
        print(f"{BAD}{label} — {mailerrors.describe(e)} [{mailerrors.classify(e)}]")
        return False


def _tcp(host, port):
    def go():
        s = socket.create_connection((host, int(port)), timeout=_TIMEOUT)
        try:
            s.settimeout(_TIMEOUT)
            try:
                banner = s.recv(120).decode(errors="replace").strip()
            except Exception:
                banner = ""
            # A banner is a server greeting, not a secret — but keep it short.
            return banner[:70] or "connected, no banner"
        finally:
            s.close()
    return go


def _credential(acct):
    def go():
        pw = config.resolve_credential(acct)
        return f"resolves ({len(pw)} chars)"      # length only — never the value
    return go


def _imap(acct):
    def go():
        M = accounts.connect(acct, timeout=_TIMEOUT * 2)
        try:
            typ, boxes = M.list()
            return f"LOGIN ok, {len(boxes or [])} folders"
        finally:
            try:
                M.logout()
            except Exception:
                pass
    return go


def _smtp(acct):
    def go():
        s = smtpsend.smtp_connect(acct)
        try:
            return "AUTH ok (nothing sent)"
        finally:
            try:
                s.quit()
            except Exception:
                pass
    return go


def check_account(acct):
    """Run every stage for one account. Returns True when all of them pass."""
    print(f"\n{acct['email']}  ({acct['kind']})")
    print(f"  imap  {acct['host']}:{acct['port']} starttls={acct['starttls']}")
    print(f"  smtp  {acct['smtp_host']}:{acct['smtp_port']} starttls={acct['smtp_starttls']}")
    ok = [
        _stage(f"TCP  {acct['host']}:{acct['port']} (IMAP)", _tcp(acct["host"], acct["port"])),
        _stage("cred resolves locally", _credential(acct)),
    ]
    # Only try a login once both halves it depends on are known good — otherwise the
    # failure is reported twice and the second report is the less specific one.
    if all(ok):
        ok.append(_stage("IMAP STARTTLS + LOGIN + LIST", _imap(acct)))
    else:
        print(f"{SKIP}IMAP login — skipped (a prerequisite above failed)")
        ok.append(False)
    smtp_up = _stage(f"TCP  {acct['smtp_host']}:{acct['smtp_port']} (SMTP)",
                     _tcp(acct["smtp_host"], acct["smtp_port"]))
    ok.append(smtp_up)
    if smtp_up and ok[1]:
        ok.append(_stage("SMTP STARTTLS + AUTH", _smtp(acct)))
    else:
        print(f"{SKIP}SMTP auth — skipped (a prerequisite above failed)")
        ok.append(False)
    return all(ok)


def main(argv):
    only = argv[1] if len(argv) > 1 and argv[1] != "all" else None
    accts = [a for a in accounts.accounts() if not only or a["email"] == only]
    if not accts:
        print(f"no enabled account matches {only!r} in mailmind.config.json")
        return 1
    results = {a["email"]: check_account(a) for a in accts}
    bad = [e for e, ok in results.items() if not ok]
    print(f"\n{len(results) - len(bad)}/{len(results)} account(s) fully reachable")
    for e in bad:
        print(f"  needs attention: {e}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
