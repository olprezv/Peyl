//! Les téléchargements de Norl en cours (après le jalon 22) : Norl écrit leur
//! progression dans `<userData>\downloads-progress.json`, un fichier local
//! (contrat : `D:\Code\Norl\docs\downloads-progress.md`). Norl écrit sous le nom
//! final dès le début (pas de `.crdownload`) : sans ce fichier, rien ne dit
//! qu'un fichier de Téléchargements est inachevé, ni ce qu'il en reste.
//!
//! On ne fait que lire ce fichier : ni réseau, ni socket. Sans Tauri, testé par
//! `cargo test`.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// La seule version du format comprise.
const VERSION: u32 = 1;
/// Au-delà, le fichier est périmé : Norl est fermé ou s'est arrêté pendant un
/// téléchargement (il le réécrit chaque seconde tant qu'il y en a un).
pub const MAX_AGE_MS: f64 = 10_000.0;
/// Le fichier est remplacé par renommage : Windows peut en refuser la lecture
/// un instant. On réessaie, sans jamais échouer.
const ATTEMPTS: usize = 3;
const RETRY: Duration = Duration::from_millis(25);

/// Un téléchargement en cours, tel que Norl l'écrit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProgressItem {
    /// Chemin complet du fichier sur le disque.
    pub path: String,
    pub filename: String,
    /// Octets reçus.
    pub received: f64,
    /// Taille totale, 0 si inconnue.
    pub total: f64,
    /// Octets par seconde (moyenne sur ~5 s), 0 si inconnue, en pause ou interrompu.
    pub speed: f64,
    /// `progressing`, `paused` ou `interrupted`.
    pub state: String,
    pub start_time: f64,
    /// Fichier dangereux téléchargé à l'écart (`downloads-pending`) : il
    /// n'arrive dans Téléchargements qu'après « Garder » dans Norl.
    pub awaiting: bool,
}

impl Default for ProgressItem {
    fn default() -> Self {
        ProgressItem {
            path: String::new(),
            filename: String::new(),
            received: 0.0,
            total: 0.0,
            speed: 0.0,
            state: "progressing".into(),
            start_time: 0.0,
            awaiting: false,
        }
    }
}

#[derive(Deserialize)]
struct ProgressFile {
    version: u32,
    updated: f64,
    #[serde(default)]
    items: Vec<ProgressItem>,
}

/// Les téléchargements d'un fichier lu, à l'heure `now_ms`. Rien si le format
/// n'est pas le bon, si le fichier est périmé ou illisible.
pub fn parse(bytes: &[u8], now_ms: f64) -> Vec<ProgressItem> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let Ok(file) = serde_json::from_slice::<ProgressFile>(bytes) else {
        return Vec::new();
    };
    if file.version != VERSION || !file.updated.is_finite() || now_ms - file.updated > MAX_AGE_MS {
        return Vec::new();
    }
    file.items
        .into_iter()
        .filter(|i| !i.path.is_empty())
        .map(|mut i| {
            if !matches!(i.state.as_str(), "progressing" | "paused" | "interrupted") {
                i.state = "progressing".into();
            }
            // Des nombres insensés (négatifs, infinis) valent « inconnu ».
            for n in [&mut i.received, &mut i.total, &mut i.speed, &mut i.start_time] {
                if !n.is_finite() || *n < 0.0 {
                    *n = 0.0;
                }
            }
            i
        })
        .collect()
}

/// Les fichiers de progression possibles : Norl installé, puis Norl en dev.
pub fn files() -> Vec<PathBuf> {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let base = PathBuf::from(appdata);
    ["Norl", "Norl-dev"]
        .iter()
        .map(|d| base.join(d).join("downloads-progress.json"))
        .collect()
}

/// Lit un fichier ; absent : rien ; refusé un instant : on réessaie.
fn read_file(path: &std::path::Path) -> Option<Vec<u8>> {
    for attempt in 0..ATTEMPTS {
        match std::fs::read(path) {
            Ok(bytes) => return Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) if attempt + 1 < ATTEMPTS => std::thread::sleep(RETRY),
            Err(_) => return None,
        }
    }
    None
}

/// Les téléchargements de Norl en cours (installé et dev réunis, un même
/// chemin une seule fois).
pub fn read(now_ms: f64) -> Vec<ProgressItem> {
    let mut out: Vec<ProgressItem> = Vec::new();
    for path in files() {
        let Some(bytes) = read_file(&path) else { continue };
        for item in parse(&bytes, now_ms) {
            if !out.iter().any(|o| o.path.eq_ignore_ascii_case(&item.path)) {
                out.push(item);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_764_669_600_000.0;

    fn file(version: u32, updated: f64, items: &str) -> Vec<u8> {
        format!(r#"{{"version":{version},"updated":{updated},"items":[{items}]}}"#).into_bytes()
    }

    const FILM: &str = r#"{"path":"C:\\DL\\film.mkv","filename":"film.mkv","received":52428800,"total":734003200,"speed":3145728,"state":"progressing","startTime":1764669583000,"awaiting":false}"#;

    #[test]
    fn lit_le_contrat() {
        let items = parse(&file(1, NOW - 900.0, FILM), NOW);
        assert_eq!(items.len(), 1);
        let i = &items[0];
        assert_eq!(i.path, r"C:\DL\film.mkv");
        assert_eq!(
            (i.received, i.total, i.speed),
            (52_428_800.0, 734_003_200.0, 3_145_728.0)
        );
        assert_eq!(i.state, "progressing");
        assert!(!i.awaiting);
        // BOM toléré, liste vide comprise.
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend(file(1, NOW, ""));
        assert!(parse(&bom, NOW).is_empty());
    }

    #[test]
    fn perime_ou_autre_version_ignore() {
        assert!(
            parse(&file(1, NOW - 10_001.0, FILM), NOW).is_empty(),
            "plus de 10 s"
        );
        assert_eq!(
            parse(&file(1, NOW - 10_000.0, FILM), NOW).len(),
            1,
            "10 s tout juste"
        );
        assert!(parse(&file(2, NOW, FILM), NOW).is_empty(), "version inconnue");
        assert!(parse(b"{ pas du json", NOW).is_empty());
        assert!(parse(b"", NOW).is_empty());
    }

    #[test]
    fn champs_manquants_ou_insenses() {
        let items = parse(
            &file(
                1,
                NOW,
                r#"{"path":"C:\\a.zip","received":-5,"state":"bizarre"},{"filename":"sans chemin"}"#,
            ),
            NOW,
        );
        assert_eq!(items.len(), 1, "une entrée sans chemin est ignorée");
        assert_eq!(items[0].received, 0.0);
        assert_eq!(items[0].total, 0.0);
        assert_eq!(items[0].state, "progressing");
        let paused = parse(
            &file(1, NOW, r#"{"path":"C:\\b.iso","state":"paused","awaiting":true}"#),
            NOW,
        );
        assert_eq!(paused[0].state, "paused");
        assert!(paused[0].awaiting);
    }

    #[test]
    fn fichier_absent_ou_dossier() {
        let dir = std::env::temp_dir().join("indexfiles-norl-progress");
        let _ = std::fs::create_dir_all(&dir);
        assert!(read_file(&dir.join("absent.json")).is_none());
        // Un dossier à la place du fichier : refusé, sans paniquer.
        assert!(read_file(&dir).is_none());
        let path = dir.join("downloads-progress.json");
        std::fs::write(&path, file(1, NOW, FILM)).unwrap();
        assert_eq!(parse(&read_file(&path).unwrap(), NOW).len(), 1);
    }
}
