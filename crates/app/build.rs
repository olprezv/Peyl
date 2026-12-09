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
    build_id();
    tauri_build::build()
}

/// La version compilée, montrée dans les réglages : le numéro de `tauri.conf.json`
/// ne bouge pas d'une compilation à l'autre, alors on y ajoute le commit et sa date
/// (`PEYL_COMMIT`, `PEYL_COMMIT_DATE`, `PEYL_DIRTY`), lus par `git`. Sans `git` (archive
/// sans dépôt), on écrit « inconnu » : la compilation ne doit jamais échouer pour ça.
fn build_id() {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let commit = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "inconnu".into());
    let date = git(&["log", "-1", "--format=%cs"]).unwrap_or_default();
    // Des fichiers suivis modifiés mais pas commités : la version ne correspond à aucun commit.
    let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    println!("cargo:rustc-env=PEYL_COMMIT={commit}");
    println!("cargo:rustc-env=PEYL_COMMIT_DATE={date}");
    println!("cargo:rustc-env=PEYL_DIRTY={}", if dirty { "1" } else { "" });
    // Relancé à chaque commit ou changement de branche (pas à chaque compilation).
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for f in [".git/HEAD", ".git/logs/HEAD", ".git/index"] {
        if root.join(f).exists() {
            println!("cargo:rerun-if-changed=../../{f}");
        }
    }
}
