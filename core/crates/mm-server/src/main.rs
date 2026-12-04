//! `mailmind-server [port]`: the Rust server on 127.0.0.1 (default port 8721), over the data MAILMIND_HOME names,
//! serving the page `just build-web` built. It makes the database if there is none and upgrades it if its version is
//! behind, then runs until it is stopped. `mailmind-server db check-upgrade` tries the upgrade on a copy first, `db
//! compact` and `db rethread` are the database's upkeep (`db_command`), and `mailmind-server page-limits` prints the
//! limits the page holds a person to (`page_limits`).

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use mm_server::environment::{self, Environment};
use mm_server::logging;
use mm_server::real;
use mm_server::workers::Workers;
use mm_server::{App, Server};

const DEFAULT_PORT: u16 = 8721;

fn main() -> ExitCode {
    logging::to_terminal(Environment::of_process().log_debug());
    logging::log_panics();
    // `mailmind-server db check-upgrade|compact|rethread [--db PATH]`: what a person asks of the database by hand.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some((db, rest)) = args.split_first()
        && db == "db"
    {
        return mm_server::db_command::main(rest);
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
                "usage: mailmind-server [port], mailmind-server db check-upgrade|compact|rethread [--db PATH], or \
                 mailmind-server page-limits [--json]"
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
    // From here on the log goes to mailmind.log in the data folder too.
    logging::keep_in(&settings.home, environment.log_debug());
    let seams = real::seams();
    let server = Server::bind(port).await.map_err(|_| format!("can't listen on 127.0.0.1:{port}"))?;
    let port = server.port().map_err(|_| "can't tell which port it listens on")?;
    let dist = environment::repo_root().join("web/dist");
    let app = Arc::new(App::assemble(&environment, &settings, dist, port, &seams)?);
    // The background work: the change queue's worker and the jobs, which the served suites never start.
    let workers =
        Workers::start(&app, environment.read_only(), environment.reconcile_secs(), environment.expire_secs());
    eprintln!("MailMind at http://127.0.0.1:{port}");
    // Nothing stops it but the process ending.
    let (_stop, stopped) = tokio::sync::watch::channel(false);
    server.run(app.clone(), stopped, Duration::from_secs(3)).await;
    workers.stop();
    app.kept.close();
    Ok(())
}
