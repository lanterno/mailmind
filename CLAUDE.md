# CLAUDE.md

This branch (`home`) is frozen; the live MailMind is on `main`. Read README.md.

**The one rule: do not change what rizq imports without changing rizq.** rizq's
mail watcher (`rizq/jobs/mail_watch.py` and `rizq/jobs/mail_scan.py`) imports
`accounts.py` from this folder and calls `accounts()`, `connect()`,
`trash_folder()` and `imap_quote()`, which lean on `config.py`, `mailsecrets.py`
and `mailmind.config.json`. Renaming one of them, or a key of the account dict
(`email`, `kind`, `host`, `port`, `starttls`, `trash`), breaks the watcher
silently until its next run. Change both sides in the same sitting.

Never print `mailmind.config.json` or anything a credential resolves to; it is
gitignored, and this repository is public. Never push this branch to `main`.
