//! `tauri::generate_context!` embarque l'interface construite (`ui/dist`) à
//! la compilation, et échoue si le dossier n'existe pas. Sur un dépôt
//! fraîchement cloné, `cargo test --workspace` doit marcher sans npm : on
//! crée alors une page d'attente, remplacée par `npm run build` (dans `ui/`).

use std::path::Path;

const PLACEHOLDER: &str = "<!doctype html><html lang=\"fr\"><meta charset=\"utf-8\"><title>IndexFiles</title>\
<body style=\"font-family:sans-serif;padding:2em\">Interface non construite : lancer <code>npm run build</code> \
dans <code>ui/</code>, puis recompiler.</body></html>";

fn main() {
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/dist");
    if !dist.join("index.html").exists() {
        std::fs::create_dir_all(&dist).expect("création de ui/dist");
        std::fs::write(dist.join("index.html"), PLACEHOLDER).expect("écriture de ui/dist/index.html");
    }
    tauri_build::build()
}
