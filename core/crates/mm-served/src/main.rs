//! The server as the API suite (tests/api) and the browser suite run it: mm-server, behind the line protocol
//! tests/support/served.py documents, with a frozen clock, a tripwire and the fake Keychain. Never shipped.
//!
//! It reads, beside MAILMIND_HOME and MAILMIND_DB_KEY: MAILMIND_TEST_NOW (where the clock stands), MAILMIND_TEST_DIST
//! (the build it serves), MAILMIND_TEST_PORT (the port, when the suite restarts it), MAILMIND_TEST_GUARDED (folders
//! the tripwire guards besides the repo root), MAILMIND_TEST_KEYCHAIN (the fake Keychain's file),
//! MAILMIND_TEST_DNS (the one nameserver a domain's mail servers are asked of, `host:port`; none is when it is unset),
//! MAILMIND_TEST_LOCAL_AI (the model servers on this Mac Settings looks for, `name=url` pairs separated by `;`:
//! set, even empty, it replaces the servers MailMind knows of, so no test probes one the machine is running), and
//! MAILMIND_TEST_SIGN_IN (Sign in with Microsoft at a stand-in, `url;IMAP port;SMTP port`: the sign-in's page and token
//! endpoint under the url, and its accounts' mail at these ports of this machine; unset, it isn't offered).
//!
//! It writes `ready <port>` on standard output once it answers, then answers each command on standard input with one
//! line: `clock <ISO 8601>`, `work <job> <JSON>`, `settle`, `check`, `unsanitized on|off`, `events`, which answers
//! `events <id>`, the id of the last event the app published (`Hub::high_water`), so a test can wait until the page has
//! applied it, and `asked`, which answers `asked <JSON>`: each name a route read of a request's body or query string
//! since the last `asked`, as `[method, path, "body" or "query", name]` (`mm_server::asked`, which only this build
//! records); at the end of its input it stops. `clock`, `work`, `settle` and `events` are `mm_testworld`'s, which the
//! Mac app's host answers for a test's home too. Standard output is the protocol's alone: the server's log goes to standard error, which the suite keeps.
//!
//! With MAILMIND_SIGN_IN_ISSUER set it is a webmail install's server (people mode), as `mailmind-server` is with it:
//! people sign in through the provider the issuer names (the suites' fake, tests/fakes/oidc_server.py) and each is
//! answered from an App of their own, in `people/<id>` under MAILMIND_HOME, behind the front. As there, it needs
//! MAILMIND_INSTALL_KEY_FILE (each person's key is derived from it) and MAILMIND_PUBLIC_NAME, and refuses
//! MAILMIND_DB_KEY. The install's own items (the OAuth client's secret, the salt of people's ids) are the fake
//! Keychain's. Each person's App meets the world through `PersonOutside` over the tripwire, reaching the install's
//! mail host and the fakes on loopback, by name alone (`Outside` is told no port), and resolving no other name. Its
//! clock is frozen, no App runs workers, and the only lines it answers are `clock`, `settle` (every open App's
//! requests), `work <job> <JSON>` (one pass of the job in every open App, answering the first that failed, or `ok`),
//! `check`, `asked` (each name a route read of a request, the front's admin and sign-in routes' among them), `open`,
//! which answers `open <n>`: how many people's Apps are open, so a test can tell one was closed, and
//! `reconcile [start]`, which runs reconcile once (a nightly run, or the one as the install starts)
//! against the directory of the issuer, with the API key the fake Keychain holds (`stalwart-api-key`), and answers
//! `reconcile <JSON>`, what it did in counts. It never runs on its own.
//!
//! With MAILMIND_TEST_LIVE set it is `just demo`'s server instead (tests/support/demo.py): the system's clock in place
//! of the frozen one (MAILMIND_TEST_NOW isn't read) and the background work started, as `mailmind-server` starts it,
//! behind the same tripwire and fake Keychain. It writes `ready <port>`, answers no command, stops at the end of its
//! input, and says each thing the tripwire refused on standard error as `Tripwire: ...`.

use std::io::{BufRead, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use mm_accounts::presets::{Server as MailServer, Settings};
use mm_kernel::seams::Clock;
use mm_oauth::installed;
use mm_server::account_tokens::SignInApps;
use mm_server::app::{Assembly, Mode};
use mm_server::environment::{Environment, SignInSettings, repo_root};
use mm_server::front::{Front, FrontParts, SignIn};
use mm_server::local_ai::LocalModelServers;
use mm_server::mail_hosts::SystemMailHosts;
use mm_server::people::{People, PeopleParts};
use mm_server::perimeter::Own;
use mm_server::person_outside::{Reach, Resolve};
use mm_server::real::{StandardError, SystemClock};
use mm_server::reconcile::{Reconcile, Run};
use mm_server::workers::Workers;
use mm_server::{App, Seams, Server};
use serde_json::Value;

use mm_served::keychain::FakeKeychain;
use mm_served::tripwire::Tripwire;
use mm_served::unsanitized::Switch;
use mm_testworld::Controls;
use mm_testworld::clock::{TestClock, parse_iso};

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// The system's allocator, counted and capped once this process is the child that draws a PDF, as mailmind-server's.
#[global_allocator]
static ALLOCATOR: mm_server::pdf_pages::Capped = mm_server::pdf_pages::Capped;

fn main() -> ExitCode {
    // Started again by itself to draw one PDF's first pages (`mm_server::pdf_pages`), as mailmind-server is.
    if std::env::args().nth(1).as_deref() == Some(mm_server::pdf_pages::SUBCOMMAND) {
        return mm_server::pdf_pages::child();
    }
    mm_kernel::log::install(Box::new(StandardError));
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(said) => {
            eprintln!("mm-served: {said}");
            ExitCode::FAILURE
        }
    }
}

/// Sign in with Microsoft at a stand-in, its accounts' mail at the stand-in servers of these two ports.
fn stand_in_sign_in(named: &str, outside: Arc<Tripwire>) -> Option<SignInApps> {
    let mut parts = named.split(';');
    let (url, imap, smtp) = (parts.next()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let (authorize, token) = (format!("{url}/authorize"), format!("{url}/token"));
    let app = installed::App::at("mailmind-test", &authorize, &token, installed::MICROSOFT.scopes, outside)?;
    let server = |port, starttls| Some(MailServer { host: "127.0.0.1", port, starttls });
    let at = Settings { kind: "imap", imap: server(imap, true), smtp: server(smtp, true), trash: None };
    Some(SignInApps { microsoft: Some(Arc::new(app)), at: Some(at) })
}

fn run() -> Result<(), String> {
    let environment = Environment::of_process();
    let settings = environment.settings()?;
    let live = environment.raw("MAILMIND_TEST_LIVE").is_some_and(|set| !set.is_empty());
    let test_clock = match live {
        true => None,
        false => {
            let now =
                environment.raw("MAILMIND_TEST_NOW").and_then(parse_iso).ok_or("MAILMIND_TEST_NOW isn't a time")?;
            Some(Arc::new(TestClock::at(now)))
        }
    };
    let clock: Arc<dyn Clock> = match &test_clock {
        Some(frozen) => frozen.clone(),
        None => Arc::new(SystemClock),
    };
    let public = environment.public_name()?;
    let dist = PathBuf::from(environment.raw("MAILMIND_TEST_DIST").ok_or("MAILMIND_TEST_DIST isn't set")?);
    let port = match environment.raw("MAILMIND_TEST_PORT").filter(|p| !p.is_empty()) {
        Some(port) => port.parse::<u16>().map_err(|_| "MAILMIND_TEST_PORT isn't a port")?,
        None => 0,
    };
    let guarded: Vec<PathBuf> = environment
        .raw("MAILMIND_TEST_GUARDED")
        .unwrap_or_default()
        .split(':')
        .filter(|f| !f.is_empty())
        .map(PathBuf::from)
        .collect();
    let tripwire = Arc::new(Tripwire::new(&repo_root(), &guarded, &[settings.home.clone(), dist.clone()]));
    let keychain = FakeKeychain::new(environment.raw("MAILMIND_TEST_KEYCHAIN").map(PathBuf::from), tripwire.clone());
    let sanitizer = Arc::new(Switch::default());
    let nameserver = match environment.raw("MAILMIND_TEST_DNS").filter(|n| !n.is_empty()) {
        Some(named) => vec![named.parse::<SocketAddr>().map_err(|_| "MAILMIND_TEST_DNS isn't host:port")?],
        None => Vec::new(),
    };
    let local_ai = match environment.raw("MAILMIND_TEST_LOCAL_AI") {
        Some(listed) => LocalModelServers::at(
            tripwire.clone(),
            LocalModelServers::listed(listed).ok_or("MAILMIND_TEST_LOCAL_AI isn't name=url pairs separated by ;")?,
        ),
        None => LocalModelServers::known(tripwire.clone()),
    };
    let sign_in = match environment.raw("MAILMIND_TEST_SIGN_IN").filter(|named| !named.is_empty()) {
        Some(named) => stand_in_sign_in(named, tripwire.clone())
            .ok_or("MAILMIND_TEST_SIGN_IN isn't the sign-in's url, an IMAP port and an SMTP port separated by ;")?,
        None => SignInApps::default(),
    };
    let seams = Seams {
        clock,
        outside: tripwire.clone(),
        keychain: Arc::new(keychain),
        sanitizer: sanitizer.clone(),
        mail_hosts: Arc::new(SystemMailHosts::asking(tripwire.clone(), nameserver)),
        local_ai: Arc::new(local_ai),
        sign_in,
        gate_time: Arc::new(mm_server::gates::Monotonic),
    };

    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|_| "no runtime")?;
    let server = runtime.block_on(Server::bind(port)).map_err(|_| format!("can't listen on 127.0.0.1:{port}"))?;
    let port = server.port().map_err(|_| "can't tell which port it listens on")?;
    if let Some(sign_in) = environment.people_mode()? {
        let test_clock = test_clock.ok_or("people mode runs on the frozen clock, never MAILMIND_TEST_LIVE's")?;
        let serving = Serve { runtime, server, port, test_clock, tripwire: &tripwire };
        return serve_people(serving, &environment, sign_in, seams);
    }
    let assembly = Assembly { own: Own { port, public }, mode: Mode::Desktop, limit: None, verdicts_by: None };
    let app = Arc::new(App::assemble_with(&environment, &settings, dist, &assembly, &seams)?);
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let serving = runtime.spawn(server.run(app.clone(), stopped, Duration::from_secs(3)));
    let Some(test_clock) = test_clock else {
        // The demo: the work a real start begins, and nothing asked of it until its input ends.
        let workers =
            Workers::start(&app, environment.read_only(), environment.reconcile_secs(), environment.expire_secs());
        say(&format!("ready {port}"));
        for line in std::io::stdin().lock().lines() {
            if line.is_err() {
                break;
            }
        }
        let _ = stop.send(true);
        let _ = runtime.block_on(serving);
        app.stop(Some(workers), Duration::ZERO);
        runtime.shutdown_timeout(Duration::from_secs(1));
        for refused in tripwire.take() {
            eprintln!("Tripwire: {refused}");
        }
        return Ok(());
    };
    let controls = Controls::new(test_clock, app);
    say(&format!("ready {port}"));

    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let (command, argument) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        if let Some(answer) = controls.answer(command, argument) {
            say(&answer);
            continue;
        }
        let answer = match command {
            "check" => checked(&tripwire),
            "unsanitized" => sanitizer.answer(argument),
            "asked" => asked(),
            other => format!("unknown command {other:?}"),
        };
        say(&answer);
    }
    let _ = stop.send(true);
    let _ = runtime.block_on(serving);
    // A request still waiting on a mail server is cut off past a second's grace.
    runtime.shutdown_timeout(Duration::from_secs(1));
    Ok(())
}

/// The `asked` line's answer: each name a route read of a request since it was last asked, the front's own routes'
/// included in people mode, as [method, path, "body" or "query", name].
fn asked() -> String {
    let asked = mm_server::asked::taken()
        .into_iter()
        .map(|(method, path, part, name)| serde_json::json!([method, path, part, name]))
        .collect();
    format!("asked {}", mm_server::json::dumps(&Value::Array(asked)))
}

/// The `check` line's answer: `ok`, or what the tripwire refused since it was last asked.
fn checked(tripwire: &Tripwire) -> String {
    let found = tripwire.take();
    if found.is_empty() {
        return "ok".to_owned();
    }
    let listed = Value::Array(found.into_iter().map(Value::String).collect());
    format!("problems {}", mm_server::json::dumps(&listed))
}

/// The names a person's App resolves in a test: none. A host it reaches is one its `Reach` allows by name, or an
/// address, which the tripwire judges; a name is never looked up, so no test asks this computer's nameservers.
#[derive(Debug)]
struct NoLookups;

impl Resolve for NoLookups {
    fn resolve(&self, _host: &str) -> std::io::Result<Vec<IpAddr>> {
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    }
}

/// What people mode serves on: the runtime, the listening server and its port, the frozen clock and the tripwire.
struct Serve<'a> {
    runtime: tokio::runtime::Runtime,
    server: Server,
    port: u16,
    test_clock: Arc<TestClock>,
    tripwire: &'a Tripwire,
}

/// People mode: the people in the home, behind the front that signs them in through the provider `sign_in` names,
/// answering the protocol's lines until its input ends; then every App closed. No App runs workers.
fn serve_people(
    serve: Serve<'_>,
    environment: &Environment,
    sign_in: SignInSettings,
    seams: Seams,
) -> Result<(), String> {
    let Serve { runtime, server, port, test_clock, tripwire } = serve;
    let settings = environment.settings()?;
    let key_file = environment.install_key_file()?.ok_or("people mode needs the install's key file")?;
    let public = environment.public_name()?.ok_or("people mode needs a public name")?;
    let dist = PathBuf::from(environment.raw("MAILMIND_TEST_DIST").ok_or("MAILMIND_TEST_DIST isn't set")?);
    let secret = mm_server::front::client_secret(&*seams.keychain)?;
    let (issuer, via) = (sign_in.issuer.clone(), sign_in.via.clone());
    // The install's mail host, and the loopback names the suites' fakes listen on: a test's allowance, never an
    // install's, by name alone, since `Outside` is told no port.
    let allowed = [sign_in.mail_host.clone(), "127.0.0.1".to_owned(), "localhost".to_owned(), "::1".to_owned()];
    let parts = PeopleParts {
        home: settings.home.clone(),
        environment: environment.clone(),
        install: seams.keychain.clone(),
        key_file,
        dist,
        own: Own::with_public(port, public),
        seams: seams.clone(),
        workers: false,
        reach: Reach::new(allowed, Arc::new(NoLookups)),
    };
    let people = Arc::new(People::open(parts)?);
    let opening = people.clone();
    let _ = runtime.block_on(runtime.spawn_blocking(move || opening.open_known()));
    let front = Arc::new(Front::new(FrontParts {
        people: people.clone(),
        sign_in: SignIn { issuer: sign_in.issuer, via: sign_in.via, client: sign_in.client, secret },
        cookie: mm_server::sessions::COOKIE.to_owned(),
        clock: seams.clock.clone(),
        outside: seams.outside.clone(),
    })?);
    // Everyone's mail was opened above: the health check answers from the first request.
    front.started();
    let reconcile = Arc::new(Reconcile::for_front(&front, &issuer, &via, &seams));
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let serving = runtime.spawn(server.run(front, stopped, Duration::from_secs(3)));
    say(&format!("ready {port}"));

    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let (command, argument) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        let answer = match command {
            "clock" => match parse_iso(argument) {
                Some(moment) => {
                    test_clock.move_to(moment);
                    "ok".to_owned()
                }
                None => "failed clock: not a time".to_owned(),
            },
            "settle" => {
                let settling = people.clone();
                let _ = runtime.block_on(runtime.spawn_blocking(move || settling.settle(mm_testworld::SETTLE)));
                "ok".to_owned()
            }
            "work" => {
                let (working, asked) = (people.clone(), argument.to_owned());
                let worked = runtime.spawn_blocking(move || {
                    let open = working.ids().into_iter().filter_map(|id| working.get(&id));
                    open.map(|person| mm_testworld::jobs::work(&person.app, &asked)).find(|said| said != "ok")
                });
                match runtime.block_on(worked) {
                    Ok(failed) => failed.unwrap_or_else(|| "ok".to_owned()),
                    Err(_) => "failed work: panicked".to_owned(),
                }
            }
            "check" => checked(tripwire),
            "asked" => asked(),
            "open" => format!("open {}", people.ids().iter().filter(|id| people.get(id).is_some()).count()),
            "reconcile" => {
                let run = if argument == "start" { Run::Start } else { Run::Nightly };
                let reconciling = reconcile.clone();
                match runtime.block_on(runtime.spawn_blocking(move || reconciling.run(run))) {
                    Ok(done) => format!("reconcile {}", mm_server::json::dumps(&done.to_json())),
                    Err(_) => "failed reconcile".to_owned(),
                }
            }
            other => format!("unknown command {other:?} in people mode"),
        };
        say(&answer);
    }
    let _ = stop.send(true);
    let _ = runtime.block_on(serving);
    let closing = people.clone();
    let _ = runtime.block_on(runtime.spawn_blocking(move || closing.close_all()));
    runtime.shutdown_timeout(Duration::from_secs(1));
    Ok(())
}
