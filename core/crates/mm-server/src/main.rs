//! `mailmind-server [port]`: the Rust server on 127.0.0.1 (default port 8721), over the data MAILMIND_HOME names,
//! serving the page `just build-web` built, or the build MAILMIND_WEB_DIR names. It keeps its secrets in the login
//! Keychain, or sealed with the install's key in the data directory where MAILMIND_INSTALL_KEY_FILE names that key's
//! file. It answers to MAILMIND_PUBLIC_NAME too, when that names it, as reached over https through a proxy on this
//! machine. With MAILMIND_SIGN_IN_ISSUER it is a webmail install's (people mode): people sign in through the install's
//! mail server, and each is answered from an App of their own (`front`), and its people are kept in step with that
//! server's directory as it starts and nightly (`reconcile`). It makes the database if there is none and upgrades it if its version is behind, then runs until Ctrl-C's SIGINT or a SIGTERM stops it, which it does
//! as a quit does: it stops serving, waits briefly for the requests being answered, stops its background work, logs
//! each kept IMAP connection out and exits 0.
//! A second signal while it stops ends it at once. `mailmind-server db check-upgrade` tries the upgrade on a copy
//! first, `db compact` and `db rethread` are the database's upkeep, `db snapshot` takes a checked copy of it, and each
//! asks it of every webmail person's database with `--all-people` (`db_command`), `mailmind-server page-limits`
//! prints the limits the page holds a person to (`page_limits`), and `mailmind-server seal ITEM` seals one of an
//! install's secrets from standard input (`seal_command`).

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use mm_server::app::{Assembly, Mode};
use mm_server::environment::{Environment, SignInSettings};
use mm_server::front::{Front, FrontParts, SignIn};
use mm_server::logging;
use mm_server::people::{People, PeopleParts, PersonId};
use mm_server::perimeter::Own;
use mm_server::person_outside::Reach;
use mm_server::real;
use mm_server::reconcile::{PeopleDirectory, Reconcile};
use mm_server::workers::Workers;
use mm_server::{App, Seams, Server};

const DEFAULT_PORT: u16 = 8721;

fn main() -> ExitCode {
    logging::to_terminal(Environment::of_process().log_debug());
    logging::log_panics();
    // `mailmind-server db check-upgrade|compact|rethread|snapshot …`: what a person asks of the database by hand.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some((db, rest)) = args.split_first()
        && db == "db"
    {
        return mm_server::db_command::main(rest);
    }
    // `mailmind-server seal ITEM [--replace] [--random]`: one of an install's secrets, sealed from standard input.
    if let Some((seal, rest)) = args.split_first()
        && seal == "seal"
    {
        return mm_server::seal_command::main(rest);
    }
    // `mailmind-server page-limits [--json]`: web/src/lib/api/limits.gen.ts, as `just gen-api` writes it, or the same
    // as JSON, which the Mac app's types are written from.
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["page-limits"] => {
            say(&mm_server::page_limits::module());
            return ExitCode::SUCCESS;
        }
        ["page-limits", "--json"] => {
            say(&format!("{}\n", mm_server::page_limits::json()));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let port = match std::env::args().nth(1).map(|p| p.parse::<u16>()) {
        None => DEFAULT_PORT,
        Some(Ok(port)) => port,
        Some(Err(_)) => {
            eprintln!(
                "usage: mailmind-server [port], mailmind-server db check-upgrade|compact|rethread|snapshot …, \
                 mailmind-server page-limits [--json] or mailmind-server seal ITEM [--replace] [--random]"
            );
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(_) => {
            eprintln!("mailmind-server: no runtime could start");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(serve(port)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(said) => {
            eprintln!("mailmind-server: {}", mm_server::on_the_command_line(&said));
            ExitCode::FAILURE
        }
    }
}

/// What a command prints: standard output, whole, and nothing said if it is closed.
fn say(text: &str) {
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

async fn serve(port: u16) -> Result<(), String> {
    let environment = Environment::of_process();
    let settings = environment.settings()?;
    let dist = environment.page_folder()?;
    // Read before it listens, so a name it can't take stops it there; never logged.
    let public = environment.public_name()?;
    let people_mode = environment.people_mode()?;
    // From here on the log goes to mailmind.log in the data folder too: once, for everyone it serves.
    logging::keep_in(&settings.home, environment.log_debug());
    let seams = real::seams_for(&environment, &settings)?;
    let server = Server::bind(port).await.map_err(|_| format!("can't listen on 127.0.0.1:{port}"))?;
    let port = server.port().map_err(|_| "can't tell which port it listens on")?;
    if let Some(sign_in) = people_mode {
        return serve_people(server, port, &environment, sign_in, seams).await;
    }
    let assembly = Assembly { own: Own { port, public }, mode: Mode::Desktop, limit: None };
    let app = Arc::new(App::assemble_with(&environment, &settings, dist, &assembly, &seams)?);
    // The background work: the change queue's worker and the jobs, which the served suites never start.
    let workers =
        Workers::start(&app, environment.read_only(), environment.reconcile_secs(), environment.expire_secs());
    // Heard from before it says it serves, so a signal sent once it has is never the default's sudden end.
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let stop = Arc::new(stop);
    stop_on_signals(&stop);
    eprintln!("MailMind at http://127.0.0.1:{port}");
    server.run(app.clone(), stopped, Duration::from_secs(3)).await;
    workers.stop();
    app.kept.close();
    Ok(())
}

/// A webmail install: the people in its data folder, each with an App of their own opened as it starts, behind the
/// front that signs them in; until a signal, then every App closed as a quit closes one.
async fn serve_people(
    server: Server,
    port: u16,
    environment: &Environment,
    sign_in: SignInSettings,
    seams: Seams,
) -> Result<(), String> {
    let settings = environment.settings()?;
    let key_file = environment.install_key_file()?.ok_or("people mode needs the install's key file")?;
    let public = environment.public_name()?.ok_or("people mode needs a public name")?;
    let secret = mm_server::front::client_secret(&*seams.keychain)?;
    let sign_in_directory = (sign_in.issuer.clone(), sign_in.via.clone());
    let parts = PeopleParts {
        home: settings.home.clone(),
        environment: environment.clone(),
        install: seams.keychain.clone(),
        key_file,
        dist: environment.page_folder()?,
        own: Own::with_public(port, public),
        seams: seams.clone(),
        workers: true,
        reach: Reach::system([sign_in.mail_host.clone()]),
    };
    let people = Arc::new(People::open(parts)?);
    // The front first: it tells the people how they sign in, so each App opened from here has its person's tokens.
    let front = Arc::new(Front::new(FrontParts {
        people: people.clone(),
        sign_in: SignIn { issuer: sign_in.issuer, via: sign_in.via, client: sign_in.client, secret },
        cookie: mm_server::sessions::COOKIE.to_owned(),
        clock: seams.clock.clone(),
        outside: seams.outside.clone(),
    })?);
    let opening = people.clone();
    let opened = tokio::task::spawn_blocking(move || opening.open_known()).await.unwrap_or(0);
    let reconciling = Arc::new(reconcile(&front, &sign_in_directory, &seams));
    let nightly = reconciling.nightly();
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let stop = Arc::new(stop);
    stop_on_signals(&stop);
    eprintln!("MailMind's webmail at http://127.0.0.1:{port}, behind its public name: {opened} people's mail open");
    server.run(front, stopped, Duration::from_secs(3)).await;
    nightly.abort();
    let _ = tokio::task::spawn_blocking(move || people.close_all()).await;
    Ok(())
}

/// Reconcile for `front`'s people against the directory of the issuer `named` (the issuer and its back channel),
/// listed with the install's sealed API key. Without the key, or with a directory that can't be made, every run is
/// refused, which the health check shows.
fn reconcile(front: &Arc<Front>, named: &(String, String), seams: &Seams) -> Reconcile {
    let (issuer, via) = named;
    let key = seams.keychain.find(mm_server::reconcile::API_KEY_ITEM).ok().flatten();
    if key.is_none() {
        mm_kernel::log::warning(
            "reconcile",
            "the mail server's API key isn't sealed: people won't be reconciled",
            &[],
            Some("no_api_key"),
        );
    }
    let directory = key.and_then(|key| {
        let named = mm_stalwart::oidc::Issuer::new(issuer, via).ok()?;
        let directory = mm_stalwart::directory::Directory::new(&named, key, seams.outside.clone()).ok()?;
        Some(Arc::new(directory) as Arc<dyn PeopleDirectory>)
    });
    let ending = front.clone();
    let end_sessions = Arc::new(move |id: &PersonId| {
        ending.sessions().end_person(id.expose());
    });
    Reconcile::new(front.people().clone(), directory, issuer, end_sessions)
}

/// Ctrl-C's SIGINT and a SIGTERM say `stop`; a second while it stops ends the process at once, as the signal would
/// have. A signal that can't be listened for keeps its default, which ends the process where it stands.
#[cfg(unix)]
fn stop_on_signals(stop: &Arc<tokio::sync::watch::Sender<bool>>) {
    use tokio::signal::unix::{SignalKind, signal};
    for kind in [SignalKind::interrupt(), SignalKind::terminate()] {
        let Ok(mut heard) = signal(kind) else { continue };
        let stop = stop.clone();
        tokio::spawn(async move {
            if heard.recv().await.is_none() {
                return;
            }
            if stop.send_replace(true) {
                std::process::exit(128 + kind.as_raw_value());
            }
            if heard.recv().await.is_some() {
                std::process::exit(128 + kind.as_raw_value());
            }
        });
    }
}

/// Ctrl-C says `stop`, where there are no Unix signals.
#[cfg(not(unix))]
fn stop_on_signals(stop: &Arc<tokio::sync::watch::Sender<bool>>) {
    let stop = stop.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = stop.send_replace(true);
        }
    });
}
