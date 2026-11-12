//! Ouvrir un fichier, ou le montrer dans l'Explorateur, avec la seule
//! bibliothèque standard : `explorer.exe` fait le travail (application par
//! défaut, sélection du fichier). Pas de plugin, pas de code `unsafe`.
//!
//! L'appelant vérifie d'abord que le chemin est un document de l'index :
//! l'interface ne peut pas faire ouvrir un chemin quelconque.

use std::io;
use std::path::Path;
use std::process::Command;

/// Ouvre le fichier avec son application par défaut.
pub fn open(path: &Path) -> io::Result<()> {
    if !path.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "fichier introuvable"));
    }
    explorer(path, false)
}

/// Ouvre le dossier du fichier dans l'Explorateur, fichier sélectionné.
pub fn reveal(path: &Path) -> io::Result<()> {
    if !path.exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "fichier introuvable"));
    }
    explorer(path, true)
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
