# MailMind (the `home` branch)

**This branch is frozen.** It is the old web version of MailMind, kept for one
reason: another program on the same machine borrows its mail accounts. The live
product is on [`main`](https://github.com/lanterno/mailmind/tree/main): native
apps over an encrypted database, which cannot open this branch's `mailmind.db`.
New work goes there, not here.

Nothing runs this copy as a service any more. Its web app (`server.py` and
`dashboard.html`) still starts with `just run`, but nobody uses it.

## What the borrower needs

rizq's mail watcher (`rizq/jobs/mail_watch.py`) and its operator tool
(`rizq/jobs/mail_scan.py`) put this folder on `sys.path` and `import accounts`:
the watcher finds it through `MAILMIND_DIR` (default: the folder beside rizq),
the tool by its absolute path. Both read mail read-only and keep no credentials
of their own. What they use:

| From | What |
|---|---|
| `accounts.py` | `accounts()`, `connect(acct, timeout=...)`, `trash_folder(acct)`, `imap_quote(s)` |
| an account dict | the keys `email`, `kind` (`gmail`, `imap` or `proton`), `host`, `port`, `starttls`, `trash` |
| `config.py` | `accounts()`, which normalises the config file, and `resolve_credential(acct)`, which `connect()` calls |
| `mailsecrets.py` | the Proton Bridge password, for `proton` accounts |
| `mailmind.config.json` | the accounts themselves (gitignored; shape in `mailmind.config.example.json`, credential styles in `config.py`'s docstring) |

`just check-config` says, per account, whether its credential resolves; it
prints ok or fail, never a secret.

## Tests

Standard library only; nothing to install.

```
just test       # classifier, HTML and CSS sanitizers, expiry rules
just verify     # the above plus pyflakes, byte-compile and the inline JS check
```

`just test` passes. Nothing tests the borrowed API above directly: a change to
it shows up as the mail watcher failing.

## License

See [LICENSE](LICENSE).
