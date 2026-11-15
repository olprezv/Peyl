//! Ouvrir un fichier, ou le montrer dans l'Explorateur, avec la seule
//! bibliothèque standard : `explorer.exe` fait le travail (application par
//! défaut, sélection du fichier). Pas de plugin, pas de code `unsafe`.
//!
//! La fenêtre de recherche vérifie d'abord que le chemin est un document de
//! l'index (`open_at`, `reveal`). L'explorateur (jalon 10) ouvre ce qu'il montre
//! (`launch`) : c'est son rôle, voir `docs/jalon10.md`, section sécurité.

use std::io;
use std::path::Path;
use std::process::Command;

use indexfiles_core::launch;
use indexfiles_core::location::Location;

/// Ouvre un fichier (application par défaut) ou un dossier (dans
/// l'Explorateur de Windows), comme un double-clic : l'explorateur du jalon 10
/// ouvre tout ce qu'il montre.
pub fn launch(path: &Path) -> io::Result<()> {
    if !path.exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "introuvable"));
    }
    explorer(path, false)
}

/// Ouvre un fichier **à la page ou à la ligne** `at` (jalon 11), si le
/// programme associé à son type est connu (`indexfiles_core::launch`) ; sinon
/// comme un double-clic. Rend vrai si la localisation a pu être passée.
pub fn open_at(path: &Path, at: Option<Location>) -> io::Result<bool> {
    if !path.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "fichier introuvable"));
    }
    if let Some(command) = at.and_then(|at| launch::open_at(path, at)) {
        // Si le programme associé ne démarre pas (désinstallé depuis), on
        // retombe sur l'ouverture ordinaire.
        if Command::new(&command.program).args(&command.args).spawn().is_ok() {
            return Ok(true);
        }
    }
    explorer(path, false).map(|()| false)
}

/// Ouvre le dossier du fichier dans l'Explorateur, fichier sélectionné.
pub fn reveal(path: &Path) -> io::Result<()> {
    if !path.exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "fichier introuvable"));
    }
    explorer(path, true)
}

/// Ouvre la Corbeille de Windows dans l'Explorateur (jalon 17) : IndexFiles y
/// envoie des fichiers, mais ne la montre pas lui-même. `shell:RecycleBinFolder`
/// est le nom que Windows donne à ce dossier virtuel.
#[cfg(windows)]
pub fn recycle_bin() -> io::Result<()> {
    Command::new("explorer.exe")
        .arg("shell:RecycleBinFolder")
        .spawn()
        .map(drop)
}

#[cfg(not(windows))]
pub fn recycle_bin() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Corbeille de Windows seulement",
    ))
}

#[cfg(windows)]
fn explorer(path: &Path, select: bool) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    // `explorer` ne suit pas les règles de guillemets habituelles :
    // `/select,"C:\a b\c.pdf"` doit arriver tel quel, d'où `raw_arg`. Un nom
    // de fichier Windows ne peut pas contenir de guillemet, donc rien à
    // échapper.
    let path = path.display().to_string();
    if path.contains('"') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "chemin invalide"));
    }
    let arg = if select {
        format!("/select,\"{path}\"")
    } else {
        format!("\"{path}\"")
    };
    // Le code de retour d'`explorer` ne veut rien dire (souvent 1) : on ne
    // l'attend pas.
    Command::new("explorer.exe").raw_arg(arg).spawn().map(drop)
}

#[cfg(not(windows))]
fn explorer(path: &Path, select: bool) -> io::Result<()> {
    let target = if select {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    Command::new("xdg-open").arg(target).spawn().map(drop)
}
