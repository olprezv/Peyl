//! Le lien avec le navigateur (jalon 16) : Norl, le navigateur de l'auteur
//! (`D:\Code\Norl`), et les traces du web que Windows garde sur les fichiers.
//!
//! - **Trouver Norl** : par la liste « Applications installées » du registre
//!   de l'utilisateur (nom affiché « Norl … », valeur `DisplayIcon`).
//! - **Ouvrir dans Norl** : Norl accepte en argument une adresse `http(s)://`
//!   ou un fichier `.html` (voir `linkFromArgv` dans Norl) ; une seconde
//!   instance passe l'adresse à la fenêtre déjà ouverte.
//! - **La page d'origine d'un téléchargement** : un navigateur (Norl, Chrome,
//!   Edge) écrit dans le flux `Zone.Identifier` du fichier l'adresse du fichier
//!   (`HostUrl`) et celle de la page d'où il vient (`ReferrerUrl`). On ne lit
//!   que ces deux lignes, et seulement des adresses `http(s)`.
//! - **Les raccourcis Internet** (`.url`) : leur ligne `URL=`.
//!
//! Aucun accès au réseau ici : on lit des fichiers locaux, et l'ouverture
//! d'une page est faite par le navigateur, à la demande de l'utilisateur.

use std::path::{Path, PathBuf};
use std::process::Command;

/// L'origine web d'un fichier téléchargé.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Origin {
    /// L'adresse du fichier lui-même.
    pub file_url: Option<String>,
    /// La page d'où il a été téléchargé.
    pub page_url: Option<String>,
}

impl Origin {
    /// Le site, pour l'affichage (`moodle.myefrei.fr`).
    pub fn host(&self) -> Option<String> {
        let url = self.page_url.as_ref().or(self.file_url.as_ref())?;
        host_of(url)
    }
}

/// `https://a.b/c?d` → `a.b` (sans identifiants ni port).
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Une adresse web acceptable à passer à un navigateur : `http(s)://`, sans
/// espace ni caractère de contrôle, de longueur raisonnable. Ni `"`, `<` ou
/// `>` : jamais valables tels quels dans une adresse (RFC 3986), et un `"`
/// pourrait couper l'argument passé à `explorer.exe` ou à Norl.
pub fn is_web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && url.len() <= 8192
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>'))
        && host_of(url).is_some()
}

/// Lit `HostUrl` et `ReferrerUrl` d'un `Zone.Identifier`.
pub fn parse_zone_identifier(text: &str) -> Origin {
    let mut origin = Origin::default();
    for line in text.lines() {
        let line = line.trim();
        let (key, value) = match line.split_once('=') {
            Some(kv) => kv,
            None => continue,
        };
        let value = value.trim();
        if !is_web_url(value) {
            continue;
        }
        match key.trim() {
            "HostUrl" => origin.file_url = Some(value.to_string()),
            "ReferrerUrl" => origin.page_url = Some(value.to_string()),
            _ => {}
        }
    }
    origin
}

/// L'origine web de `path`, si Windows en a gardé une (flux NTFS
/// `Zone.Identifier`, écrit par les navigateurs).
pub fn download_origin(path: &Path) -> Option<Origin> {
    if !path.is_file() {
        return None;
    }
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let bytes = std::fs::read(PathBuf::from(stream)).ok()?;
    if bytes.len() > 64 * 1024 {
        return None;
    }
    let origin = parse_zone_identifier(&String::from_utf8_lossy(&bytes));
    (origin.file_url.is_some() || origin.page_url.is_some()).then_some(origin)
}

/// L'adresse d'un raccourci Internet (`.url` : `[InternetShortcut]` puis
/// `URL=…`), si c'est une adresse web.
pub fn internet_shortcut(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > 64 * 1024 {
        return None;
    }
    let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line.eq_ignore_ascii_case("[InternetShortcut]");
            continue;
        }
        if in_section
            && let Some(url) = line.strip_prefix("URL=").or_else(|| line.strip_prefix("url="))
            && is_web_url(url.trim())
        {
            return Some(url.trim().to_string());
        }
    }
    None
}

/// Le programme d'une entrée « Applications installées » : `DisplayIcon`
/// (`"C:\…\Norl.exe",0`), sinon `InstallLocation\<nom>.exe`.
fn program_of(icon: Option<&str>, location: Option<&str>, exe: &str) -> Option<PathBuf> {
    if let Some(icon) = icon {
        let path = icon.trim().trim_matches('"');
        let path = match path.rsplit_once(',') {
            Some((p, n)) if n.trim().parse::<i32>().is_ok() => p.trim().trim_matches('"'),
            _ => path,
        };
        if path.to_ascii_lowercase().ends_with(".exe") {
            return Some(PathBuf::from(path));
        }
    }
    let location = location?.trim().trim_matches('"');
    (!location.is_empty()).then(|| Path::new(location).join(exe))
}

/// Cherche un programme par son nom affiché (le début : « Norl » pour
/// « Norl 1.65.0 ») dans une liste (nom, icône, dossier).
pub fn find_program(
    entries: &[(String, Option<String>, Option<String>)],
    name: &str,
    exe: &str,
) -> Option<PathBuf> {
    entries.iter().find_map(|(display, icon, location)| {
        let display = display.trim();
        let matches = display == name
            || display
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(' ') || rest.is_empty());
        if !matches {
            return None;
        }
        program_of(icon.as_deref(), location.as_deref(), exe).filter(|p| p.is_file())
    })
}

/// Norl, s'il est installé pour l'utilisateur.
#[cfg(windows)]
pub fn norl() -> Option<PathBuf> {
    find_program(&crate::watch::win32::installed_programs(), "Norl", "Norl.exe")
}

#[cfg(not(windows))]
pub fn norl() -> Option<PathBuf> {
    None
}

/// Ce que Norl sait ouvrir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Une adresse `http(s)`.
    Url(String),
    /// Un fichier `.html`/`.htm` local.
    Html(PathBuf),
}

/// Ce que Norl peut ouvrir pour ce fichier : une page `.html`, l'adresse d'un
/// raccourci `.url`. `None` sinon.
pub fn target_for(path: &Path) -> Option<Target> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => path.is_file().then(|| Target::Html(path.to_path_buf())),
        "url" => internet_shortcut(path).map(Target::Url),
        _ => None,
    }
}

/// La commande qui ouvre `target` dans le navigateur `exe`. L'adresse est un
/// argument à part entière (pas de shell) ; elle est vérifiée avant.
pub fn command(exe: &Path, target: &Target) -> Option<Command> {
    let arg = match target {
        Target::Url(url) if is_web_url(url) => url.clone(),
        Target::Html(path) => path.display().to_string(),
        Target::Url(_) => return None,
    };
    let mut command = Command::new(exe);
    // `--` n'est pas compris de Norl : l'adresse ne commence jamais par `-`.
    command.arg(arg);
    Some(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_identifier() {
        let text = "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://moodle.example.fr/course/view.php?id=12\r\nHostUrl=https://cdn.example.com/f/cours.pdf\r\n";
        let o = parse_zone_identifier(text);
        assert_eq!(
            o.page_url.as_deref(),
            Some("https://moodle.example.fr/course/view.php?id=12")
        );
        assert_eq!(o.file_url.as_deref(), Some("https://cdn.example.com/f/cours.pdf"));
        assert_eq!(o.host().as_deref(), Some("moodle.example.fr"));
        // Pas d'adresse web : rien (about:internet, file:, javascript:…).
        let o = parse_zone_identifier(
            "[ZoneTransfer]\nZoneId=3\nHostUrl=about:internet\nReferrerUrl=javascript:alert(1)\n",
        );
        assert_eq!(o, Origin::default());
        assert_eq!(
            parse_zone_identifier("HostUrl=https://a b/").file_url,
            None,
            "espace refusé"
        );
    }

    #[test]
    fn hotes_et_adresses() {
        assert_eq!(
            host_of("https://user:pw@Site.Example:8443/x").as_deref(),
            Some("site.example")
        );
        assert_eq!(host_of("https:///x"), None);
        assert!(is_web_url("http://a.fr"));
        assert!(!is_web_url("file:///C:/x"));
        assert!(!is_web_url("https://a.fr/\nx"));
        assert!(!is_web_url("-https://a.fr"));
        assert!(!is_web_url(r#"https://a.fr/"/select,C:\x"#));
        assert!(!is_web_url("https://a.fr/<b>"));
    }

    #[test]
    fn programme_installe() {
        let dir = std::env::temp_dir().join("indexfiles-web-tests");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Norl.exe");
        std::fs::write(&exe, b"x").unwrap();
        let entries = vec![
            ("Norlande".to_string(), Some(format!("{},0", exe.display())), None),
            (
                "Norl 1.65.0".to_string(),
                Some(format!("\"{}\",0", exe.display())),
                None,
            ),
        ];
        assert_eq!(find_program(&entries, "Norl", "Norl.exe"), Some(exe.clone()));
        let by_dir = vec![("Norl".to_string(), None, Some(dir.display().to_string()))];
        assert_eq!(find_program(&by_dir, "Norl", "Norl.exe"), Some(exe.clone()));
        let missing = vec![("Norl".to_string(), Some(r"C:\nexiste\pas.exe".to_string()), None)];
        assert_eq!(
            find_program(&missing, "Norl", "Norl.exe"),
            None,
            "le programme doit exister"
        );
        let only_other = vec![("Norlande".to_string(), Some(exe.display().to_string()), None)];
        assert_eq!(find_program(&only_other, "Norl", "Norl.exe"), None);
    }

    #[test]
    fn raccourcis_et_cibles() {
        let dir = std::env::temp_dir().join("indexfiles-web-cibles");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let url = dir.join("Moodle.url");
        std::fs::write(
            &url,
            "[InternetShortcut]\r\nURL=https://moodle.example.fr/\r\nIconIndex=0\r\n",
        )
        .unwrap();
        assert_eq!(
            target_for(&url),
            Some(Target::Url("https://moodle.example.fr/".into()))
        );
        let bad = dir.join("Local.url");
        std::fs::write(
            &bad,
            "[InternetShortcut]\nURL=file:///C:/Windows/system32/calc.exe\n",
        )
        .unwrap();
        assert_eq!(target_for(&bad), None, "seulement des adresses web");
        let page = dir.join("cours.html");
        std::fs::write(&page, "<p>x</p>").unwrap();
        assert_eq!(target_for(&page), Some(Target::Html(page.clone())));
        assert_eq!(target_for(&dir.join("notes.txt")), None);
        let exe = Path::new(r"C:\App\Norl.exe");
        assert!(command(exe, &Target::Url("javascript:x".into())).is_none());
        let c = command(exe, &Target::Url("https://a.fr/".into())).unwrap();
        assert_eq!(c.get_args().collect::<Vec<_>>(), ["https://a.fr/"]);
    }

    /// Le vrai flux NTFS `Zone.Identifier`, écrit puis relu.
    #[cfg(windows)]
    #[test]
    fn flux_zone_identifier() {
        let dir = std::env::temp_dir().join("indexfiles-web-flux");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cours.pdf");
        std::fs::write(&file, b"%PDF").unwrap();
        assert_eq!(download_origin(&file), None, "pas de flux : pas d'origine");
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        std::fs::write(
            PathBuf::from(stream),
            "[ZoneTransfer]
ZoneId=3
ReferrerUrl=https://moodle.example.fr/c
",
        )
        .unwrap();
        let origin = download_origin(&file).expect("flux relu");
        assert_eq!(origin.host().as_deref(), Some("moodle.example.fr"));
        assert_eq!(
            std::fs::read(&file).unwrap(),
            b"%PDF",
            "le fichier lui-même est intact"
        );
    }

    /// Sur ce portable : Norl est-il trouvé ? (sonde, sans rien lancer)
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn sonde_norl() {
        println!("Norl : {:?}", norl());
    }
}
