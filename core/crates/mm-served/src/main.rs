//! The server as the API suite (tests/api) and the browser suite run it: mm-server, behind the line protocol
//! tests/support/served.py documents, with a frozen clock, a tripwire and the fake Keychain. Never shipped.
//!
//! It reads, beside MAILMIND_HOME and MAILMIND_DB_KEY: MAILMIND_TEST_NOW (where the clock stands), MAILMIND_TEST_DIST
//! (the build it serves), MAILMIND_TEST_PORT (the port, when the suite restarts it), MAILMIND_TEST_GUARDED (folders
//! the tripwire guards besides the repo root), MAILMIND_TEST_KEYCHAIN (the fake Keychain's file),
//! MAILMIND_TEST_DNS (the one nameserver a domain's mail servers are asked of, `host:port`; none is when it is unset)
//! and MAILMIND_TEST_LOCAL_AI (the model servers on this Mac Settings looks for, `name=url` pairs separated by `;`:
//! set, even empty, it replaces the servers MailMind knows of, so no test probes one the machine is running).
//!
//! It writes `ready <port>` on standard output once it answers, then answers each command on standard input with one
//! line: `clock <ISO 8601>`, `work <job> <JSON>`, `settle`, `check`, `unsanitized on|off`, `events`, which answers
//! `events <id>`, the id of the last event the app published (`Hub::high_water`), so a test can wait until the page has
//! applied it, and `asked`, which answers `asked <JSON>`: each name a route read of a request's body or query string
//! since the last `asked`, as `[method, path, "body" or "query", name]` (`mm_server::asked`, which only this build
//! records); at the end of its input it stops. `clock`, `work`, `settle` and `events` are `mm_testworld`'s, which the
//! Mac app's host answers for a test's home too. Standard output is the protocol's alone: the server's log goes to standard error, which the suite keeps.
//!
//! With MAILMIND_TEST_LIVE set it is `just demo`'s server instead (tests/support/demo.py): the system's clock in place
//! of the frozen one (MAILMIND_TEST_NOW isn't read) and the background work started, as `mailmind-server` starts it,
//! behind the same tripwire and fake Keychain. It writes `ready <port>`, answers no command, stops at the end of its
//! input, and says each thing the tripwire refused on standard error as `Tripwire: ...`.

use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use mm_kernel::seams::Clock;
use mm_server::app::{Assembly, Mode};
use mm_server::environment::{Environment, repo_root};
use mm_server::local_ai::LocalModelServers;
use mm_server::mail_hosts::SystemMailHosts;
use mm_server::perimeter::Own;
use mm_server::real::{StandardError, SystemClock};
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

fn main() -> ExitCode {
    mm_kernel::log::install(Box::new(StandardError));
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(said) => {
            eprintln!("mm-served: {said}");
            ExitCode::FAILURE
        }
    }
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
    let seams = Seams {
        clock,
        outside: tripwire.clone(),
        keychain: Arc::new(keychain),
        sanitizer: sanitizer.clone(),
        mail_hosts: Arc::new(SystemMailHosts::asking(tripwire.clone(), nameserver)),
        local_ai: Arc::new(local_ai),
    };

    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|_| "no runtime")?;
    let server = runtime.block_on(Server::bind(port)).map_err(|_| format!("can't listen on 127.0.0.1:{port}"))?;
    let port = server.port().map_err(|_| "can't tell which port it listens on")?;
    let assembly = Assembly { own: Own { port, public }, mode: Mode::Desktop };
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
        workers.stop();
        app.kept.close();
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
            "check" => {
                let found = tripwire.take();
                if found.is_empty() {
                    "ok".to_owned()
                } else {
                    let listed = Value::Array(found.into_iter().map(Value::String).collect());
                    format!("problems {}", mm_server::json::dumps(&listed))
                }
            }
            "unsanitized" => sanitizer.answer(argument),
            "asked" => {
                let asked = mm_server::asked::taken()
                    .into_iter()
                    .map(|(method, path, part, name)| serde_json::json!([method, path, part, name]))
                    .collect();
                format!("asked {}", mm_server::json::dumps(&Value::Array(asked)))
            }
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
