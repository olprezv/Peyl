//! Ouvrir un document **à la bonne page ou ligne** (jalon 11).
//!
//! Il n'y a pas de façon standard de dire « ouvre ce PDF à la page 12 » :
//! chaque programme a sa syntaxe. On lit donc le programme associé au type
//! de fichier (comme l'Explorateur le lancerait, `AssocQueryStringW`), puis on
//! construit sa ligne de commande s'il est connu :
//!
//! | Programme | Page / ligne |
//! |---|---|
//! | Chrome, Edge, Brave, Vivaldi, Firefox | `file:///C:/…/cours.pdf#page=12` |
//! | SumatraPDF | `-page 12 cours.pdf` |
//! | Acrobat, Acrobat Reader | `/A "page=12" cours.pdf` |
//! | VS Code | `--goto notes.md:40` |
//! | Notepad++ | `-n40 notes.md` |
//! | Sublime Text | `notes.md:40` |
//!
//! Un programme inconnu (ou le Bloc-notes, qui n'a pas d'option de ligne) :
//! `None`, et l'appelant ouvre le fichier normalement.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::location::Location;

/// La commande à lancer : le programme et ses arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

/// La commande qui ouvre `path` à `location`, si le programme associé est
/// connu. Lit l'association de Windows.
pub fn open_at(path: &Path, location: Location) -> Option<Command> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let program = associated(&format!(".{ext}"))?;
    command_for(&program, path, location)
}

#[cfg(windows)]
fn associated(ext: &str) -> Option<PathBuf> {
    crate::watch::win32::associated_executable(ext)
}

#[cfg(not(windows))]
fn associated(_ext: &str) -> Option<PathBuf> {
    None
}

/// La ligne de commande pour `program` (logique pure, testée sans rien lancer).
pub fn command_for(program: &Path, path: &Path, location: Location) -> Option<Command> {
    let exe = program.file_name()?.to_string_lossy().to_lowercase();
    let file = path.as_os_str().to_os_string();
    let args: Vec<OsString> = match (location, exe.as_str()) {
        (Location::Page(n), "chrome.exe" | "msedge.exe" | "brave.exe" | "vivaldi.exe" | "firefox.exe") => {
            vec![format!("{}#page={n}", file_url(path)).into()]
        }
        (Location::Page(n), "sumatrapdf.exe") => vec!["-page".into(), n.to_string().into(), file],
        (Location::Page(n), "acrobat.exe" | "acrord32.exe") => {
            vec!["/A".into(), format!("page={n}").into(), file]
        }
        (Location::Line(n), "code.exe" | "code - insiders.exe" | "codium.exe") => {
            let mut target = file;
            target.push(format!(":{n}"));
            vec!["--goto".into(), target]
        }
        (Location::Line(n), "notepad++.exe") => vec![format!("-n{n}").into(), file],
        (Location::Line(n), "sublime_text.exe") => {
            let mut target = file;
            target.push(format!(":{n}"));
            vec![target]
        }
        _ => return None,
    };
    Some(Command {
        program: program.to_path_buf(),
        args,
    })
}

/// `C:\Cours\a b.pdf` → `file:///C:/Cours/a%20b.pdf` (RFC 8089). Tout octet
/// UTF-8 hors des caractères sûrs est encodé en `%XX` : un `#` dans un nom ne
/// se confond pas avec l'ancre de la page.
pub fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let (prefix, rest) = match text.strip_prefix("//") {
        // `\\serveur\partage\a.pdf` → `file://serveur/partage/a.pdf`
        Some(unc) => ("file://", unc.to_string()),
        None => ("file:///", text.trim_start_matches('/').to_string()),
    };
    let mut out = String::from(prefix);
    for byte in rest.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/:".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn args(program: &str, path: &str, location: Location) -> Option<Vec<String>> {
        command_for(Path::new(program), Path::new(path), location)
            .map(|c| c.args.iter().map(|a| a.to_string_lossy().into_owned()).collect())
    }

    // Chemins Windows (lecteur, barres obliques inverses).
    #[cfg(windows)]
    #[test]
    fn par_programme() {
        let pdf = r"C:\Cours\Série #2.pdf";
        assert_eq!(
            args(
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                pdf,
                Location::Page(12)
            ),
            Some(vec!["file:///C:/Cours/S%C3%A9rie%20%232.pdf#page=12".to_string()])
        );
        assert_eq!(
            args(r"C:\x\SumatraPDF.exe", pdf, Location::Page(3)),
            Some(vec!["-page".into(), "3".into(), pdf.into()])
        );
        assert_eq!(
            args(r"C:\x\Acrobat.exe", pdf, Location::Page(3)),
            Some(vec!["/A".into(), "page=3".into(), pdf.into()])
        );
        let md = r"C:\Cours\notes.md";
        assert_eq!(
            args(r"C:\x\Code.exe", md, Location::Line(40)),
            Some(vec!["--goto".into(), format!("{md}:40")])
        );
        assert_eq!(
            args(r"C:\x\notepad++.exe", md, Location::Line(7)),
            Some(vec!["-n7".into(), md.into()])
        );
        // Inconnu, ou pas d'option : ouverture normale.
        assert_eq!(args(r"C:\Windows\notepad.exe", md, Location::Line(7)), None);
        assert_eq!(args(r"C:\x\chrome.exe", pdf, Location::Line(7)), None);
        assert_eq!(args(r"C:\x\POWERPNT.EXE", r"C:\a.pptx", Location::Slide(2)), None);
    }

    #[test]
    fn adresses_file() {
        assert_eq!(
            file_url(Path::new(r"\\nas\cours\a.pdf")),
            "file://nas/cours/a.pdf"
        );
        assert_eq!(
            file_url(Path::new(r"D:\a&b(1).pdf")),
            "file:///D:/a%26b%281%29.pdf"
        );
    }

    #[cfg(windows)]
    #[test]
    fn association_de_windows() {
        // `.txt` est toujours associé à quelque chose sous Windows.
        let program = associated(".txt").expect("programme des .txt");
        assert!(
            program.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")),
            "{program:?}"
        );
        // Une extension inconnue donne quand même un programme (le choix « Ouvrir
        // avec ») : `command_for` ne le connaît pas, d'où une ouverture normale.
        if let Some(other) = associated(".zzz-pas-de-programme") {
            assert!(command_for(&other, Path::new(r"C:.zzz"), Location::Page(1)).is_none());
        }
    }
}
