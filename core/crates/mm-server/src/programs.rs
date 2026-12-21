//! The programs that read mail over MCP, in an app that opens no port of its own (`Mode::Hosted`, the Mac app's
//! process): its person turns the door on, chooses its port, and lets each program in or out (`routes::programs`).
//!
//! The door is a socket on 127.0.0.1 that answers `/mcp` alone, through `mcp_door`, as a server answers it: no page and
//! no route is there, so nothing a program sends it can reach what the app's own window does. It is open while the
//! person has it on and the app runs. Where another program has the port as the app starts, or as the person turns the
//! door on, it is tried again every few seconds; where it has another port the person is choosing, the choice is refused
//! and what was open stays so.
//!
//! Turning it off ends the connections it had too: a program that kept one open is answered no more.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, Response};
use mm_accounts::Directory;
use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::log::{self, Field};
use mm_kernel::seams::{Clock, Secret};
use mm_kernel::when;
use mm_mcp::changes::Shown;
use mm_mcp::consumers::{Consumers, May, New, Permission};
use mm_mcp::door::{Choice, Door};
use mm_mcp::ports::{CallTrail, Made};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::{AbortHandle, JoinSet};

use crate::mcp_wiring::Mcp;
use crate::perimeter::{self, Own};
use crate::serve::{self, Work};
use crate::{answer, mcp_door};

const TAG: &str = "mcp";
const NO_SUCH: &str = "There is no program of that name.";
/// How long until a port another program had is tried again.
const AGAIN: Duration = Duration::from_secs(5);
/// How long closing the door waits for its port to be let go: it is let go at once, but on a thread of the runtime's.
const LET_GO: Duration = Duration::from_secs(1);

/// What `Programs` is made of.
pub(crate) struct ProgramsParts {
    pub mcp: Mcp,
    pub door: Door,
    pub trail: Arc<dyn CallTrail>,
    pub directory: Arc<Directory>,
    pub clock: Arc<dyn Clock>,
    pub work: Arc<Work>,
}

/// The door, and who may come in by it.
#[derive(Debug)]
pub struct Programs {
    mcp: Arc<Mcp>,
    door: Door,
    trail: Arc<dyn CallTrail>,
    directory: Arc<Directory>,
    clock: Arc<dyn Clock>,
    work: Arc<Work>,
    standing: Mutex<Standing>,
}

#[derive(Debug, Default)]
struct Standing {
    listening: Option<Listening>,
    /// The app is closing: no door opens again.
    closed: bool,
}

/// The door open at a port, or being tried, until it drops.
#[derive(Debug)]
struct Listening {
    port: u16,
    open: Arc<AtomicBool>,
    task: AbortHandle,
    gone: mpsc::Receiver<()>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.task.abort();
        // Nothing is ever sent: it ends as the task lets go of the port.
        let _ = self.gone.recv_timeout(LET_GO);
    }
}

/// The socket, and what says it is gone, dropped in that order.
struct Held {
    listener: TcpListener,
    _gone: mpsc::Sender<()>,
}

/// A socket on 127.0.0.1:`port`. It must be called on a thread of the runtime's.
fn bound(port: u16) -> std::io::Result<TcpListener> {
    let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))?;
    listener.set_nonblocking(true)?;
    TcpListener::from_std(listener)
}

impl Programs {
    pub(crate) fn new(parts: ProgramsParts) -> Programs {
        let ProgramsParts { mcp, door, trail, directory, clock, work } = parts;
        Programs { mcp: Arc::new(mcp), door, trail, directory, clock, work, standing: Mutex::default() }
    }

    fn standing(&self) -> MutexGuard<'_, Standing> {
        // Each change under it is whole by the time it is let go.
        self.standing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The person's choice; off where it can't be read, which the log says.
    fn choice(&self) -> Choice {
        self.door.choice().unwrap_or_else(|fault| {
            log::warning(TAG, "whether programs are answered couldn't be read", &[], Some(fault.class));
            Choice::default()
        })
    }

    /// Open the door if the person left it on: what the app does once as it starts, on a thread of its runtime's. A port
    /// another program has is tried again until it is free.
    pub fn start(&self) {
        let choice = self.choice();
        let mut standing = self.standing();
        if !choice.on || standing.closed || standing.listening.is_some() {
            return;
        }
        let first = bound(choice.port).ok();
        if first.is_none() {
            waits(choice.port);
        }
        standing.listening = Some(self.listen(choice.port, first));
    }

    /// Close the door, as the app closes: it doesn't open again.
    pub fn close(&self) {
        let mut standing = self.standing();
        standing.closed = true;
        standing.listening = None;
    }

    /// How things stand, as `/api/programs` answers it (`Programs`).
    pub fn state(&self) -> Result<Value, Failure> {
        let choice = self.choice();
        let open = self.standing().listening.as_ref().is_some_and(|at| at.open.load(Ordering::SeqCst));
        let last = self.trail.last_calls()?;
        let programs = self.mcp.consumers.all()?.into_iter().map(|one| {
            json!({"name": one.name, "accounts": one.accounts, "trash": one.trash, "drafts": one.may.drafts,
                   "marks": one.may.marks, "moves": one.may.moves, "created": one.created,
                   "last_asked": last.get(&one.id)})
        });
        Ok(json!({
            "on": choice.on,
            "open": open,
            "port": choice.port,
            "url": format!("http://127.0.0.1:{}{}", choice.port, mcp_door::PATH),
            "programs": programs.collect::<Vec<_>>(),
        }))
    }

    /// Turn the door on or off, or move it to another port: what isn't named stays. Turned on where another program has
    /// its port, it waits for that port, as it does when the app starts. Any other port that can't be opened is refused,
    /// and nothing changes.
    pub fn change(&self, on: Option<bool>, port: Option<i64>) -> Result<(), Failure> {
        let mut standing = self.standing();
        if standing.closed {
            return Err(Fault::new("Closed").into());
        }
        let was = self.choice();
        let choice = was.changed(on, port)?;
        let stays = standing
            .listening
            .as_ref()
            .is_some_and(|at| choice.on && at.port == choice.port && at.open.load(Ordering::SeqCst));
        if stays {
            return self.door.choose(choice);
        }
        let first = match choice.on.then(|| bound(choice.port)) {
            None => None,
            Some(Ok(listener)) => Some(listener),
            Some(Err(error)) if choice.port == was.port && error.kind() == ErrorKind::AddrInUse => None,
            Some(Err(error)) => return Err(taken(choice.port, &error)),
        };
        self.door.choose(choice)?;
        standing.listening = None;
        if choice.on {
            if first.is_none() {
                waits(choice.port);
            }
            standing.listening = Some(self.listen(choice.port, first));
        }
        Ok(())
    }

    /// Let a program in: its token, which is shown to the person this once and kept as its digest alone.
    pub fn add(&self, name: &str, accounts: &[String], trash: bool, may: May) -> Result<Secret, Failure> {
        let accounts = known(&self.directory, accounts)?;
        let drawn = Drawn::new()?;
        drawn.admit(&self.mcp.consumers, &*self.clock, name, &accounts, trash, may)?;
        Ok(drawn.token)
    }

    /// Give one each of these permissions, or take it back, from its next request.
    pub fn allow(&self, name: &str, asked: &[(Permission, bool)]) -> Result<(), Failure> {
        if self.mcp.consumers.allow(name, asked)? {
            return Ok(());
        }
        Err(Problem::not_found(NO_SUCH).into())
    }

    /// What programs changed, as `/api/programs/changes` answers it (`ProgramChanges`).
    pub fn changes(&self) -> Result<Value, Failure> {
        let shown = self.mcp.changes.listed()?.into_iter().map(|Shown { change, standing, undoable }| {
            let mut one = match &change.made {
                Made::Draft(draft) => json!({
                    "kind": "draft",
                    "subject": draft.as_ref().and_then(|draft| draft.subject.as_deref()),
                    "messages": null,
                    "read": null,
                    "starred": null,
                    "folder": null,
                }),
                Made::Marks(marks) => json!({
                    "kind": "marks",
                    // Of one message alone: many have none between them.
                    "subject": match &marks[..] {
                        [one] => one.now.as_ref().and_then(|now| now.subject.as_deref()),
                        _ => None,
                    },
                    "messages": marks.len(),
                    "read": marks.iter().find_map(|one| one.mark.read),
                    "starred": marks.iter().find_map(|one| one.mark.starred),
                    "folder": null,
                }),
                Made::Moves { to, each } => json!({
                    "kind": "moves",
                    "subject": match &each[..] {
                        [one] => one.subject.as_deref(),
                        _ => None,
                    },
                    "messages": each.len(),
                    "read": null,
                    "starred": null,
                    "folder": to,
                }),
            };
            one["id"] = json!(change.id);
            one["program"] = json!(change.name);
            one["account"] = json!(change.account);
            one["at"] = json!(change.at);
            one["standing"] = json!(standing.word());
            one["undoable"] = json!(undoable);
            one
        });
        Ok(json!({"changes": shown.collect::<Vec<_>>()}))
    }

    /// Undo one of them: the draft it wrote is deleted, the messages it marked or filed are as they were.
    pub fn undo(&self, id: i64) -> Result<(), Failure> {
        self.mcp.changes.undo(id)
    }

    /// Let one in no longer, from its next request.
    pub fn revoke(&self, name: &str) -> Result<(), Failure> {
        if self.mcp.consumers.revoke(name)? {
            return Ok(());
        }
        Err(Problem::not_found(NO_SUCH).into())
    }

    /// Answer at `port`, with `first` where its socket is open already.
    fn listen(&self, port: u16, first: Option<TcpListener>) -> Listening {
        let open = Arc::new(AtomicBool::new(first.is_some()));
        let (held, gone) = mpsc::channel();
        let (mcp, work, now_open) = (self.mcp.clone(), self.work.clone(), open.clone());
        let task = tokio::spawn(async move {
            let listener = match first {
                Some(listener) => listener,
                None => loop {
                    tokio::time::sleep(AGAIN).await;
                    if let Ok(listener) = bound(port) {
                        now_open.store(true, Ordering::SeqCst);
                        break listener;
                    }
                },
            };
            let held = Held { listener, _gone: held };
            let own = Own::loopback(port);
            let answering = move |request| {
                let (mcp, work, own) = (mcp.clone(), work.clone(), own.clone());
                async move { answered(&own, &work, &mcp, request).await }
            };
            let mut connections = JoinSet::new();
            loop {
                let stream = serve::accepted(&held.listener, port).await;
                // Those that have ended are let go of as the next one comes.
                while connections.try_join_next().is_some() {}
                connections.spawn(serve::connection(stream, answering.clone()));
            }
        });
        Listening { port, open, task: task.abort_handle(), gone }
    }
}

/// What is asked at the door: `/mcp`, and no other path.
async fn answered(own: &Own, work: &Work, mcp: &Mcp, request: Request<Body>) -> Response<Body> {
    let path = serve::path_as_sent(request.uri());
    if path == mcp_door::PATH {
        return mcp_door::answer(own, work, mcp, request).await;
    }
    let mut response = answer::no_route(request.method().as_str(), &path);
    perimeter::add_answer_headers(response.headers_mut(), &path, false);
    response
}

/// The door is to open at `port` once the program that has it lets go.
fn waits(port: u16) {
    let port = port.to_string();
    log::warning(TAG, "programs can't be answered yet: port %(port)s is taken", &[(Field::Port, &port)], None);
}

/// Why the door didn't open at `port`.
fn taken(port: u16, error: &std::io::Error) -> Failure {
    let said = match error.kind() {
        ErrorKind::AddrInUse => format!("Another program is using port {port}. Choose another port."),
        _ => format!("MailMind can\u{2019}t use port {port}. Choose another port."),
    };
    Problem::new(Kind::Conflict, said).into()
}

/// Each of `asked` as the Directory writes it, once: every one must be an account MailMind reads.
pub(crate) fn known(directory: &Directory, asked: &[String]) -> Result<Vec<String>, Failure> {
    let accounts = directory.accounts()?;
    let mut named: Vec<String> = Vec::new();
    for address in asked {
        let found = accounts.iter().find(|account| account.email.eq_ignore_ascii_case(address));
        let found =
            found.ok_or_else(|| Problem::refused(format!("{address} isn\u{2019}t an account MailMind reads.")))?;
        if !named.contains(&found.email) {
            named.push(found.email.clone());
        }
    }
    Ok(named)
}

/// What a new program is known by: the id its calls are recorded under, and its token.
pub(crate) struct Drawn {
    id: String,
    pub token: Secret,
}

impl Drawn {
    pub fn new() -> Result<Drawn, Failure> {
        const NO_RANDOM: &str = "the system's random source failed";
        let failed = || Problem::refused(NO_RANDOM);
        let token = Secret::new(perimeter::new_token().map_err(|_| failed())?);
        let id = crate::bound::drawn(8).map_err(|_| failed())?;
        Ok(Drawn { id: format!("c{}", id.iter().map(|byte| format!("{byte:02x}")).collect::<String>()), token })
    }

    /// Let it in as `name`, to read `accounts`.
    pub fn admit(
        &self,
        consumers: &Consumers,
        clock: &dyn Clock,
        name: &str,
        accounts: &[String],
        trash: bool,
        may: May,
    ) -> Result<(), Failure> {
        let created = when::iso(clock.now());
        consumers.add(&New { id: &self.id, name, token: &self.token, accounts, trash, may, created: &created })
    }
}
