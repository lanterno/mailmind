# GentleMail in MailMind

Open Settings → Accounts, add an account, and select **More options**, then choose **GentleMail**. Enter your mailbox address, your GentleMail HTTPS hostname, and an API key scoped to that mailbox. Give the key permission to read messages and attachments and to send mail. MailMind keeps the credential in the macOS Keychain.

On Android, open **Accounts → GentleMail**. Enter the mailbox address, HTTPS hostname and mailbox API key,
then test the connection before adding the account. MailMind protects the key with Android Keystore.

Give the mailbox key **Organize** permission to sync read status with GentleMail. When the deployment lacks the organize endpoint or the mailbox key lacks permission, MailMind remembers read status in its encrypted local database. In Android AI settings, enable **Include GentleMail in cloud AI** to use your chosen cloud provider with this account.

Use the ordinary inbox, message reader, and composer. MailMind downloads mail from the existing GentleMail deployment and sends replies through its API. Connecting the account does not require DNS changes or a mailbox migration.

This integration supports personal mailboxes with fewer than 100 messages in each synced folder. The API used here returns at most 100 per folder without a continuation token. At the limit, MailMind reports a sync error to avoid treating a partial result as the whole mailbox. Server-side filing and deletion are outside this integration.
