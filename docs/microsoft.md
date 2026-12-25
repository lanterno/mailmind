# Signing in with Microsoft

Outlook.com, Hotmail, Live and Microsoft 365 take no password from a mail app: a person signs in on Microsoft's page in
their browser, and MailMind logs in with the token that gives. The code is finished and tested against a stand-in for
Microsoft (`tests/fakes/microsoft_sign_in.py`), but a release can't offer it yet. **MailMind has to be registered with
Microsoft first**, which takes its owner's Microsoft account. Until then Settings recognises these addresses and says
they can't be added ([#47](https://github.com/lanterno/mailmind/issues/47)).

## Register MailMind

It takes an Azure account with an active subscription, which can be a free one.

1. Decide which account to register with. An app registered by a personal Microsoft account can never have a verified
   publisher (see [below](#an-unverified-publisher)); one registered by a work or school account in a tenant of the
   owner's can.
2. At [entra.microsoft.com](https://entra.microsoft.com), open **Entra ID › App registrations › New registration**.
3. Name it MailMind: people see the name on Microsoft's page.
4. Under **Supported account types** choose the one for any Entra ID tenant and personal Microsoft accounts.
5. Once it is registered, open **Authentication › Add a platform › Mobile and desktop applications** and give the
   redirect URI `http://localhost`, with no port. Not `127.0.0.1`: Microsoft takes that one only through the manifest.
6. Copy the **Application (client) ID** from the Overview page. Make no client secret: an installed app can't keep one,
   and MailMind sends none.

The client id is no secret. Try it before it goes into the code:

```bash
MAILMIND_MICROSOFT_CLIENT=<the client id> just run     # the page
MAILMIND_MICROSOFT_CLIENT=<the client id> /Applications/MailMind.app/Contents/MacOS/MailMind     # the Mac app
```

Then add an Outlook.com address in Settings. Its mail over IMAP is off until its owner turns it on, in Outlook.com's own
Settings › Mail › Forwarding and IMAP
([Microsoft's page](https://support.microsoft.com/office/d088b986-291d-42b8-9564-9c414e2aa040)); MailMind says so when
the mailbox refuses the sign-in. Check that mail comes in, that a message sends, and that both still work two hours
later, when the first token has ended.

When it works, set `real::MICROSOFT_CLIENT` (`core/crates/mm-server/src/real.rs`) to it, and every build offers the
sign-in. The README's words that say Microsoft isn't supported go in the same commit.

## An unverified publisher

Microsoft shows an app's publisher as unverified until its owner verifies it, and may stop people in other
organisations from consenting to it: their administrator has to. Verifying is free. It needs a verified Microsoft
partner account, a domain set as the app's publisher domain, and an app registered with a work or school account.

An organisation may also have IMAP or authenticated SMTP turned off for its mailboxes. MailMind can't change that:
their administrator can.

## How the sign-in works

- **The page.** `POST /api/accounts/sign-in` begins one and answers with the address of Microsoft's page, which Settings
  opens in the browser. The page's address holds PKCE's challenge (S256), a `state` and the address typed.
- **The way back.** Microsoft sends the browser to `http://localhost:<port>`, a port `mm-oauth` opens on loopback for
  that sign-in alone, for ten minutes at most (`sign_ins::LONGEST`). It takes one answer, with the right `state`.
- **The account.** The code is exchanged for an access token and a refresh token, and the account is saved only once
  its mailbox has let the token in, since a person may have signed in as somebody else. `mailmind.config.json` says
  `{"signed_in": "microsoft"}` and no more. Settings asks how it went at `GET /api/accounts/sign-in?id=…`.
- **The servers.** `outlook.office365.com` for IMAP, and for SMTP `smtp-mail.outlook.com` for Microsoft's own domains or
  `smtp.office365.com` for an organisation's, each with XOAUTH2.
- **The tokens.** An access token lasts about an hour, and is held in memory alone. The refresh token is kept in the
  Keychain (`sign-in:<address>`), in parts where it is long (`kept_in_parts`), and Microsoft gives a new one at each use.
  One lasts 90 days unused.
- **When it ends.** Where Microsoft refuses the refresh token (a password changed, access taken back, 90 days gone by), the
  account stays with its mail, and each login says `SignInNeeded` until its person signs in again in Settings.
- **Taking it back.** Removing the account deletes the token here. MailMind stays among the apps the person's Microsoft
  account has let in until they remove it there.

What is offered is `real::sign_in`'s to say: nothing on a phone, where the app stops while its person is in the
browser, and nothing to a webmail person, whose accounts the install provides.
