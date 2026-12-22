// The app's own command is named here, so it needs a permission, and capabilities/ grants exactly that one.
fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&["core_answer"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("the Tauri build step failed");
}
