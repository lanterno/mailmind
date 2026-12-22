//! The desktop shell: the web shell's page in a native window, and the core running natively in this process.
//!
//! The page speaks the JSON lines of `mm_app::wire` over one command and nothing else: `core_answer` takes a line and
//! answers with the line the core says to it. No plugin is loaded, so the page reaches no file, shell or network
//! through Tauri.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::Instant;

use mm_app::wire::answer_line;
use mm_app::{DbKey, Session};
use tauri::{Manager, State};

mod measure;

/// The line that answers `line`. `async` has Tauri run it off the window's thread, which never waits on the database.
#[tauri::command(async)]
fn core_answer(core: State<'_, Session>, line: String) -> String {
    answer_line(&core, &line)
}

fn main() {
    let launched = Instant::now();
    tauri::Builder::default()
        .setup(move |app| {
            app.manage(open_demo(app.path().app_data_dir()?)?);
            // Made here rather than in tauri.conf.json, to follow the page's title.
            tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                .title("MailMind")
                .inner_size(1100.0, 760.0)
                .min_inner_size(480.0, 360.0)
                .on_document_title_changed(move |window, title| measure::title_changed(&window, &title, launched))
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![core_answer])
        .run(tauri::generate_context!())
        .expect("the desktop shell could not start");
}

/// Step 0 opens only the demo mailbox: 100,000 fictional messages, made in the app's data folder on first launch
/// and keyed with the fixture key, which guards only fictional mail.
fn open_demo(folder: std::path::PathBuf) -> Result<Session, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(&folder)?;
    let (database, key) = (folder.join("demo.db"), DbKey::from_bytes(mm_fixtures::FIXTURE_KEY));
    if !database.exists() {
        mm_fixtures::build(&database, &key, mm_fixtures::BUDGET_MESSAGES, mm_fixtures::SEED)?;
    }
    Ok(Session::open(&database, &key)?)
}
