//! MailMind's authenticated connection to the GentleMail REST API.
use mm_kernel::seams::{Outside, Secret};
use mm_net::http::{self, Endpoint, Response};
use serde::Deserialize;
use std::time::Duration;
use zeroize::Zeroizing;

pub(crate) struct Client {
    endpoint: Endpoint,
    key: Secret,
}

#[derive(Deserialize)]
struct Page<T> {
    data: Vec<T>,
}

#[derive(Deserialize)]
struct Mailbox {
    address: String,
    active: bool,
    permissions: Vec<String>,
}

/// The host an account names, if the service may be at it: a name of letters, digits, dots and hyphens.
fn service_host(host: Option<&str>) -> Option<&str> {
    host.filter(|h| !h.is_empty() && h.bytes().all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c)))
}

impl Client {
    pub(crate) fn for_host(host: Option<&str>, key: Secret) -> Result<Self, &'static str> {
        let host = service_host(host).ok_or("InvalidGentleMailOrigin")?;
        Self::new(&format!("https://{host}"), key)
    }

    pub(crate) fn new(origin: &str, key: Secret) -> Result<Self, &'static str> {
        let endpoint = Endpoint::parse(origin).ok_or("InvalidGentleMailOrigin")?;
        if !endpoint.tls || !endpoint.base.is_empty() || origin.contains(['?', '#']) {
            return Err("InvalidGentleMailOrigin");
        }
        if !key.expose().starts_with("gm_")
            || !key.expose().bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return Err("InvalidGentleMailKey");
        }
        Ok(Self { endpoint, key })
    }

    fn get(&self, outside: &dyn Outside, path: &str, timeout: Duration) -> Result<Response, &'static str> {
        outside.reach(&self.endpoint.host).map_err(|_| "GentleMailUnreachable")?;
        let bearer = Zeroizing::new(format!("Bearer {}", self.key.expose()));
        let request = Zeroizing::new(http::request(
            "GET",
            path,
            &self.endpoint.host_header(),
            &[("Authorization", &bearer)],
            None,
        ));
        let response = self.endpoint.send(&request, timeout).map_err(|_| "GentleMailUnreachable")?;
        match response.status {
            200 => Ok(response),
            401 | 403 => Err("GentleMailAccessDenied"),
            _ => Err("GentleMailRequestFailed"),
        }
    }

    pub(crate) fn verify(&self, outside: &dyn Outside, address: &str, timeout: Duration) -> Result<(), &'static str> {
        let response = self.get(outside, "/api/v1/mailboxes", timeout)?;
        let page: Page<Mailbox> = serde_json::from_slice(&response.body).map_err(|_| "InvalidGentleMailResponse")?;
        page.data
            .iter()
            .any(|m| {
                m.active
                    && m.address.eq_ignore_ascii_case(address)
                    && ["read", "send"].iter().all(|p| m.permissions.iter().any(|v| v == p))
            })
            .then_some(())
            .ok_or("GentleMailAccessDenied")
    }
}

use base64::{Engine, engine::general_purpose::STANDARD};
use mail_builder::MessageBuilder;
use mm_accounts::{Account, Directory};
use mm_compose::sending_ports::NotSent;
use mm_mailbox::session::ServerError;
use mm_store::Database;
use mm_store::gentlemail::{self as gentlemail_ids, Listed};
use serde_json::json;
use sha2::{Digest, Sha256};
#[cfg(any(test, target_os = "macos"))]
use std::path::{Path, PathBuf};
use std::sync::Arc;
const INVALID: ServerError = ServerError::Refused("InvalidGentleMailResponse");
#[derive(Deserialize)]
struct Item<T> {
    data: T,
}
#[derive(Deserialize)]
struct Address {
    address: String,
    name: Option<String>,
}
impl Address {
    fn pair(&self) -> (String, String) {
        (clean(self.name.as_deref().unwrap_or("")), clean(&self.address))
    }
}
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}
#[derive(Deserialize)]
struct Attachment {
    id: String,
    filename: String,
    content_type: String,
}
#[derive(Deserialize)]
pub(crate) struct Message {
    pub id: String,
    pub folder: String,
    pub is_read: bool,
    date: String,
    subject: String,
    from: Address,
    to: Vec<Address>,
    cc: Vec<Address>,
    message_id: Option<String>,
    in_reply_to: Option<String>,
    reply_to: Option<String>,
    text: Option<String>,
    html: Option<String>,
    text_truncated: bool,
    attachments: Vec<Attachment>,
}
impl Message {
    pub fn timestamp(&self) -> Result<i64, ServerError> {
        mail_parser::DateTime::parse_rfc3339(&self.date).map(|d| d.to_timestamp()).ok_or(INVALID)
    }
    fn builder(&self) -> Result<MessageBuilder<'static>, ServerError> {
        let mut b = MessageBuilder::new()
            .date(self.timestamp()?)
            .from(self.from.pair())
            .to(self.to.iter().map(Address::pair).collect::<Vec<_>>())
            .subject(clean(&self.subject))
            .message_id(bare_message_id(self.message_id.as_deref().unwrap_or(&self.id)));
        if !self.cc.is_empty() {
            b = b.cc(self.cc.iter().map(Address::pair).collect::<Vec<_>>());
        }
        if let Some(reply) = &self.in_reply_to {
            b = b.in_reply_to(bare_message_id(reply));
        }
        if let Some(reply) = &self.reply_to {
            b = b.reply_to(clean(reply));
        }
        Ok(b)
    }
    pub fn headers(&self) -> Result<Vec<u8>, ServerError> {
        self.builder()?.text_body("").write_to_vec().map_err(|_| INVALID)
    }
}
// mail-builder supplies the outer angle brackets when serializing an RFC message ID.
fn bare_message_id(value: &str) -> String {
    clean(value.trim().trim_matches(['<', '>']))
}

fn segment(id: &str) -> Result<&str, ServerError> {
    if !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) {
        Ok(id)
    } else {
        Err(INVALID)
    }
}
fn escaped(address: &str) -> String {
    address
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect()
}
/// The SHA-256 of a Message-ID, its angle brackets left off: what the database knows a message the service listed by.
fn digest_of(message_id: &str) -> [u8; 32] {
    Sha256::digest(message_id.trim_matches(['<', '>']).as_bytes()).into()
}

/// Where the connection kept `account`'s numbers before migration 53: a plain SQLite file of its own, named for the
/// SHA-256 of the service's host and the address, in `root`. None when the account names no host the service may be.
#[cfg(any(test, target_os = "macos"))]
fn old_ids_file(root: &Path, account: &Account) -> Option<PathBuf> {
    let host = service_host(account.host.as_str())?;
    let identity = format!("{host}\n{}", account.email);
    let name: String = Sha256::digest(identity.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    Some(root.join(format!("{name}.sqlite3")))
}

/// Each GentleMail account's numbers and Message-IDs, from the plain file its connection kept them in before migration
/// 53, carried into the database once and the file deleted, as the app starts. A file that can't be carried is left
/// for the next start, and the log says so by its count alone.
#[cfg(target_os = "macos")]
pub(crate) fn import_old_ids(directory: &Directory, database: &Database) {
    let (Some(root), Ok(accounts)) = (crate::environment::gentlemail_mapping_dir(), directory.accounts()) else {
        return;
    };
    import_old_ids_from(&root, &accounts, database);
}

/// `import_old_ids` for `accounts`, with the old files in `root`: how many were left for the next start.
#[cfg(any(test, target_os = "macos"))]
fn import_old_ids_from(root: &Path, accounts: &[Account], database: &Database) -> usize {
    let mut left = 0;
    for account in accounts.iter().filter(|a| a.kind == "gentlemail") {
        let Some(file) = old_ids_file(root, account) else { continue };
        if mm_store::gentlemail::import(database, &account.email, &file).is_err() {
            left += 1;
        }
    }
    if left > 0 {
        mm_kernel::log::warning(
            "accounts",
            "%(count)s GentleMail account(s) kept their message numbers in a file MailMind couldn't carry into the \
             database: the next start tries again",
            &[(mm_kernel::log::Field::Count, &left.to_string())],
            None,
        );
    }
    left
}

pub(crate) struct MailboxSession {
    client: Client,
    address: String,
    database: Arc<Database>,
}
impl MailboxSession {
    pub fn open(
        account: &Account,
        key: Secret,
        outside: &dyn Outside,
        database: Arc<Database>,
        timeout: Duration,
    ) -> Result<Self, ServerError> {
        let client = Client::for_host(account.host.as_str(), key).map_err(ServerError::Refused)?;
        client.verify(outside, &account.email, timeout).map_err(ServerError::Refused)?;
        Ok(Self { client, address: account.email.clone(), database })
    }
    pub fn snapshot(&self, outside: &dyn Outside, timeout: Duration) -> Result<Vec<(u32, Message)>, ServerError> {
        let mut all = Vec::new();
        for folder in ["inbox", "sent", "archive", "spam", "trash"] {
            let path = format!("/api/v1/messages?mailbox={}&folder={folder}&limit=100", escaped(&self.address));
            let r = self.client.get(outside, &path, timeout).map_err(ServerError::Unreachable)?;
            let page: Page<Message> = serde_json::from_slice(&r.body).map_err(|_| INVALID)?;
            if page.data.len() == 100 {
                return Err(ServerError::Refused("GentleMailPaginationRequired"));
            }
            all.extend(page.data);
        }
        all.sort_by(|a, b| (&a.date, &a.id).cmp(&(&b.date, &b.id)));
        for m in &all {
            segment(&m.id)?;
        }
        // Every page asked first, then one write block: none stays open while the service answers.
        let digests: Vec<Option<[u8; 32]>> = all.iter().map(|m| m.message_id.as_deref().map(digest_of)).collect();
        let listed: Vec<Listed<'_>> =
            all.iter().zip(&digests).map(|(m, d)| Listed { id: &m.id, digest: d.as_ref().map(|d| &d[..]) }).collect();
        let uids = gentlemail_ids::number(&self.database, &self.address, &listed).map_err(ServerError::Failed)?;
        let local = gentlemail_ids::local_read(&self.database, &self.address).map_err(ServerError::Failed)?;
        Ok(uids
            .into_iter()
            .zip(all)
            .map(|(uid, mut message)| {
                if let Some(read) = local.get(&uid) {
                    message.is_read = *read;
                }
                (uid, message)
            })
            .collect())
    }
    pub fn set_read(&self, outside: &dyn Outside, id: &str, read: bool, timeout: Duration) -> Result<(), ServerError> {
        let client = &self.client;
        outside.reach(&client.endpoint.host).map_err(|_| ServerError::Unreachable("GentleMailUnreachable"))?;
        let path = format!("/api/v1/messages/{}", segment(id)?);
        let auth = Zeroizing::new(format!("Bearer {}", client.key.expose()));
        let body = if read { br#"{"action":"read"}"#.as_slice() } else { br#"{"action":"unread"}"#.as_slice() };
        let request = Zeroizing::new(http::request(
            "POST",
            &path,
            &client.endpoint.host_header(),
            &[("Authorization", &auth), ("Content-Type", "application/json")],
            Some(body),
        ));
        let response =
            client.endpoint.send(&request, timeout).map_err(|_| ServerError::Unreachable("GentleMailUnreachable"))?;
        match response.status {
            200..=299 => {
                gentlemail_ids::remember_read(&self.database, &self.address, id, None).map_err(ServerError::Failed)
            }
            403..=405 => gentlemail_ids::remember_read(&self.database, &self.address, id, Some(read))
                .map_err(ServerError::Failed),
            _ => Err(ServerError::Refused("GentleMailReadChangeFailed")),
        }
    }
    pub fn body(&self, outside: &dyn Outside, id: &str, timeout: Duration) -> Result<Vec<u8>, ServerError> {
        let path = format!("/api/v1/messages/{}", segment(id)?);
        let r = self.client.get(outside, &path, timeout).map_err(ServerError::Unreachable)?;
        let Item { data: m }: Item<Message> = serde_json::from_slice(&r.body).map_err(|_| INVALID)?;
        if m.text_truncated && m.html.is_none() {
            return Err(ServerError::Refused("GentleMailBodyTruncated"));
        }
        let mut b = m.builder()?;
        if let Some(text) = m.text {
            b = b.text_body(text)
        }
        if let Some(html) = m.html {
            b = b.html_body(html)
        }
        for a in m.attachments {
            let path = format!("/api/v1/attachments/{}", segment(&a.id)?);
            let part = self.client.get(outside, &path, timeout).map_err(ServerError::Unreachable)?;
            b = b.attachment(clean(&a.content_type), clean(&a.filename), part.body);
        }
        b.write_to_vec().map_err(|_| INVALID)
    }
}
pub(crate) fn send(
    account: &Account,
    directory: &Directory,
    outside: &dyn Outside,
    database: Arc<Database>,
    raw: &[u8],
    recipients: &[String],
) -> Result<(), NotSent> {
    let rejected = NotSent { said: "GentleMail rejected the message", permanent: true, unanswered: false };
    let uncertain = NotSent { said: "GentleMail delivery unconfirmed", permanent: false, unanswered: true };
    let key = directory.password(account).map_err(|_| rejected)?;
    let session =
        MailboxSession::open(account, key, outside, database, Duration::from_secs(20)).map_err(|_| rejected)?;
    let client = &session.client;
    let m = mm_content::mime::parse(raw);
    let fields = mm_content::mime::fields(raw);
    let bcc: Vec<_> = recipients.iter().filter(|r| !fields.recipient_addrs.contains(&r.to_ascii_lowercase())).collect();
    let mut files = Vec::new();
    for a in &m.attachments {
        let (bytes, _) = mm_content::mime::extract_part(raw, a.part_id).ok_or(rejected)?;
        files.push(json!({"filename":a.filename,"content_type":a.content_type,"content":STANDARD.encode(bytes)}));
    }
    let parse = |v: &str| {
        mail_parser::MessageParser::default()
            .parse(format!("To: {v}\r\n\r\n").as_bytes())
            .and_then(|m| {
                m.to().map(|a| a.mailboxes().filter_map(|a| a.address().map(str::to_owned)).collect::<Vec<_>>())
            })
            .unwrap_or_default()
    };
    let mut payload = json!({"from":account.email,"to":parse(&m.to),"cc":parse(&m.cc),"bcc":bcc,"subject":fields.subject,"text":m.text,"html":m.html,"attachments":files});
    if !fields.in_reply_to.is_empty() {
        let digest = digest_of(&fields.in_reply_to);
        let remote = gentlemail_ids::answered(&session.database, &session.address, &digest).map_err(|_| rejected)?;
        if let Some(id) = remote {
            payload["reply_to_message_id"] = id.into();
        }
    }
    let body = Zeroizing::new(payload.to_string());
    outside.reach(&client.endpoint.host).map_err(|_| rejected)?;
    let auth = Zeroizing::new(format!("Bearer {}", client.key.expose()));
    let req = Zeroizing::new(http::request(
        "POST",
        "/api/v1/send",
        &client.endpoint.host_header(),
        &[("Authorization", &auth), ("Content-Type", "application/json")],
        Some(body.as_bytes()),
    ));
    let r = client.endpoint.send(&req, Duration::from_secs(45)).map_err(|_| uncertain)?;
    match r.status {
        200..=299 => Ok(()),
        400..=499 => Err(rejected),
        _ => Err(uncertain),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_kernel::seams::{Clock, Moment, Tripped};

    #[derive(Debug)]
    struct Frozen;

    impl Clock for Frozen {
        fn now(&self) -> Moment {
            Moment::from_micros(1_793_620_800_000_000)
        }
    }

    #[derive(Debug)]
    struct Open;

    impl Outside for Open {
        fn open(&self, _path: &Path) -> Result<(), Tripped> {
            Ok(())
        }

        fn reach(&self, _host: &str) -> Result<(), Tripped> {
            Ok(())
        }

        fn run(&self, _program: &str) -> Result<(), Tripped> {
            Ok(())
        }
    }

    fn account(kind: &str, email: &str, host: &str) -> Account {
        Account::from_entry(&json!({"type": kind, "email": email, "host": host})).unwrap()
    }

    #[test]
    fn an_accounts_old_file_is_named_for_the_host_and_the_address() {
        let root = Path::new("/nowhere");
        let ada = account("gentlemail", "ada@example.test", "mail.example.test");
        let named = old_ids_file(root, &ada).unwrap();
        let hex: String =
            Sha256::digest(b"mail.example.test\nada@example.test").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(named, root.join(format!("{hex}.sqlite3")));
        assert_ne!(named, old_ids_file(root, &account("gentlemail", "bea@example.test", "mail.example.test")).unwrap());
        assert_eq!(old_ids_file(root, &account("gentlemail", "ada@example.test", "mail example.test")), None);
    }

    #[test]
    fn each_gentlemail_accounts_old_file_is_looked_for_and_one_that_wont_carry_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let database =
            Database::new(dir.path().join("mailmind.db"), mm_store::DbKey::from_bytes([0x5e; 32]), Arc::new(Open));
        database.ready(&Frozen).unwrap();
        let old = dir.path().join("GentleMail");
        std::fs::create_dir(&old).unwrap();
        let (ada, bea) = (
            account("gentlemail", "ada@example.test", "mail.example.test"),
            account("gentlemail", "bea@example.test", "mail.example.test"),
        );
        let imap = account("imap", "cy@example.test", "imap.example.test");
        // None there: nothing to carry, and nothing left.
        assert_eq!(import_old_ids_from(&old, &[ada.clone(), bea.clone(), imap.clone()], &database), 0);
        // Ada's is no database: it is left for the next start. An IMAP account's is never looked for.
        let adas = old_ids_file(&old, &ada).unwrap();
        std::fs::write(&adas, b"not a database at all, and long enough to be read as one's header").unwrap();
        std::fs::write(old_ids_file(&old, &imap).unwrap(), b"not a database either, and as long as the other").unwrap();
        assert_eq!(import_old_ids_from(&old, &[ada, bea, imap], &database), 1);
        assert!(adas.exists());
    }

    #[test]
    fn reconstructs_ids_with_one_pair_of_brackets() {
        let message = MessageBuilder::new()
            .message_id(bare_message_id("<sample@example.test>"))
            .in_reply_to(bare_message_id("parent@example.test"))
            .text_body("test")
            .write_to_vec()
            .unwrap();
        let headers = String::from_utf8(message).unwrap();
        assert!(headers.contains("Message-ID: <sample@example.test>"));
        assert!(headers.contains("In-Reply-To: <parent@example.test>"));
    }
}
