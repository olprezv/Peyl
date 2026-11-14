//! Les fichiers que l'aperçu en grand montre tels quels (jalon 16), sans Tauri :
//! photos, vidéos et sons.
//!
//! Avant, une photo partait en entier en base64 dans la réponse JSON (une
//! photo de 5 Mo devenait 7 Mo de texte). Maintenant, l'aperçu demande une
//! **adresse** (`http://ifmedia.localhost/<jeton>.<ext>`) et la WebView lit le
//! fichier par le protocole `ifmedia` de l'application, par morceaux
//! (requêtes `Range`) : une vidéo se lit et s'avance sans être chargée en
//! entier, et rien ne passe par le réseau (WebView2 intercepte le protocole
//! dans le processus).
//!
//! **Seuls les fichiers que l'interface a demandé à montrer** sont servis :
//! chacun reçoit un jeton, et le protocole ne connaît que les jetons donnés
//! (les 64 derniers). Pas de fichier dans le nuage (le lire le
//! téléchargerait).

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MEDIA_ORIGIN: &str = "http://ifmedia.localhost";
/// Jetons gardés (les plus anciens sont oubliés).
const MAX_FILES: usize = 64;
/// Une réponse lit au plus ce nombre d'octets (une plage plus longue est
/// raccourcie ; la WebView redemande la suite).
const CHUNK: u64 = 4 << 20;
/// Sans plage demandée (une image), le fichier est rendu en entier jusqu'à
/// cette taille.
const WHOLE_MAX: u64 = 64 << 20;

/// Le type d'un fichier montrable tel quel, d'après son extension.
pub fn mime(ext: &str) -> Option<&'static str> {
    Some(match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        // Pas de SVG : du XML qui peut charger d'autres ressources.
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" | "aac" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        _ => return None,
    })
}

fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

#[derive(Default)]
struct Tokens {
    list: VecDeque<(String, PathBuf)>,
    counter: u64,
}

pub struct MediaFiles {
    tokens: Mutex<Tokens>,
    blobs: Mutex<Blobs>,
    salt: u64,
}

impl Default for MediaFiles {
    fn default() -> Self {
        MediaFiles::new()
    }
}

impl MediaFiles {
    pub fn new() -> MediaFiles {
        let salt = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        MediaFiles {
            tokens: Mutex::new(Tokens::default()),
            blobs: Mutex::new(Blobs::default()),
            salt,
        }
    }

    /// L'adresse de `path` pour la page, ou `None` (pas un fichier montrable,
    /// absent, dans le nuage).
    pub fn url(&self, path: &Path) -> Option<String> {
        let ext = ext_of(path);
        mime(&ext)?;
        if !path.is_file() || indexfiles_core::icons::cloud_only(path) {
            return None;
        }
        let mut tokens = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((token, _)) = tokens.list.iter().find(|(_, p)| p == path) {
            return Some(format!("{MEDIA_ORIGIN}/{token}.{ext}"));
        }
        tokens.counter += 1;
        let seed = format!("{}|{}|{}", self.salt, tokens.counter, path.display());
        let token = format!("{:016x}", fnv1a(seed.as_bytes()));
        tokens.list.push_back((token.clone(), path.to_path_buf()));
        while tokens.list.len() > MAX_FILES {
            tokens.list.pop_front();
        }
        Some(format!("{MEDIA_ORIGIN}/{token}.{ext}"))
    }

    /// Le fichier d'une adresse (`/<jeton>.<ext>`), s'il a été donné.
    pub fn path(&self, request_path: &str) -> Option<PathBuf> {
        let name = request_path.trim_start_matches('/');
        let token = name.split('.').next()?;
        let tokens = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        tokens
            .list
            .iter()
            .find(|(t, _)| t == token)
            .map(|(_, p)| p.clone())
    }
}

/// Les images tirées d'un document (aperçu Office, jalon 16), gardées en
/// mémoire le temps de l'aperçu : au plus [`BLOB_BYTES`] octets, les plus
/// anciennes partent.
const BLOB_BYTES: usize = 48 << 20;

#[derive(Default)]
struct Blobs {
    list: VecDeque<(String, &'static str, std::sync::Arc<Vec<u8>>)>,
    bytes: usize,
    counter: u64,
}

impl MediaFiles {
    /// Garde une image en mémoire et rend son adresse.
    pub fn put_blob(&self, mime: &'static str, bytes: Vec<u8>) -> Option<String> {
        if bytes.len() > BLOB_BYTES / 4 {
            return None;
        }
        let mut blobs = self.blobs.lock().unwrap_or_else(|e| e.into_inner());
        blobs.counter += 1;
        let seed = format!("blob|{}|{}", self.salt, blobs.counter);
        let token = format!("b{:015x}", fnv1a(seed.as_bytes()) >> 4);
        blobs.bytes += bytes.len();
        blobs
            .list
            .push_back((token.clone(), mime, std::sync::Arc::new(bytes)));
        while blobs.bytes > BLOB_BYTES {
            let Some((_, _, old)) = blobs.list.pop_front() else {
                break;
            };
            blobs.bytes -= old.len();
        }
        Some(format!("{MEDIA_ORIGIN}/{token}"))
    }

    /// Une image gardée par [`MediaFiles::put_blob`].
    pub fn blob(&self, request_path: &str) -> Option<(&'static str, std::sync::Arc<Vec<u8>>)> {
        let token = request_path.trim_start_matches('/');
        let blobs = self.blobs.lock().unwrap_or_else(|e| e.into_inner());
        blobs
            .list
            .iter()
            .find(|(t, _, _)| t == token)
            .map(|(_, mime, bytes)| (*mime, bytes.clone()))
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Une réponse du protocole, indépendante de Tauri.
#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    fn empty(status: u16) -> Reply {
        Reply {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
}

/// La plage demandée (`bytes=a-b`, `bytes=a-`, `bytes=-n`) dans un fichier de
/// `len` octets : (début, fin incluse), bornée à [`CHUNK`]. `None` : plage
/// invalide.
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    // Une seule plage (la WebView n'en demande pas plusieurs).
    let (a, b) = spec.split(',').next()?.trim().split_once('-')?;
    let (start, end) = match (a.trim(), b.trim()) {
        ("", "") => return None,
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (len.saturating_sub(n), len.checked_sub(1)?)
        }
        (a, "") => (a.parse().ok()?, len.checked_sub(1)?),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.min(len.checked_sub(1)?)),
    };
    if start > end || start >= len {
        return None;
    }
    Some((start, end.min(start + CHUNK - 1)))
}

/// Lit le fichier pour une requête : la plage demandée (206), ou le fichier
/// entier s'il est petit (200).
pub fn respond(path: &Path, range: Option<&str>) -> Reply {
    let Some(mime) = mime(&ext_of(path)) else {
        return Reply::empty(404);
    };
    let Ok(mut file) = File::open(path) else {
        return Reply::empty(404);
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return Reply::empty(404);
    };
    let mut headers = vec![
        ("Content-Type", mime.to_string()),
        ("Accept-Ranges", "bytes".to_string()),
        // Jamais gardé par la WebView : une copie de tes fichiers n'a rien à faire dans
        // son cache (et une photo modifiée se montre à jour).
        ("Cache-Control", "no-store".to_string()),
    ];
    let (status, start, end) = match range {
        Some(range) => match parse_range(range, len) {
            Some((start, end)) => {
                headers.push(("Content-Range", format!("bytes {start}-{end}/{len}")));
                (206, start, end)
            }
            None => {
                return Reply {
                    status: 416,
                    headers: vec![("Content-Range", format!("bytes */{len}"))],
                    body: Vec::new(),
                };
            }
        },
        None if len == 0 => (200, 0, 0),
        None if len <= WHOLE_MAX => (200, 0, len - 1),
        None => return Reply::empty(413),
    };
    let count = if len == 0 { 0 } else { end - start + 1 };
    let mut body = vec![0u8; count as usize];
    if file.seek(SeekFrom::Start(start)).is_err() || file.read_exact(&mut body).is_err() {
        return Reply::empty(500);
    }
    headers.push(("Content-Length", count.to_string()));
    Reply {
        status,
        headers,
        body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("indexfiles-media-tests").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn plages() {
        assert_eq!(parse_range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(parse_range("bytes=2-4", 10), Some((2, 4)));
        assert_eq!(parse_range("bytes=2-400", 10), Some((2, 9)));
        assert_eq!(parse_range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(parse_range("bytes=10-", 10), None, "au-delà de la fin");
        assert_eq!(parse_range("bytes=5-2", 10), None);
        assert_eq!(parse_range("octets=0-1", 10), None);
        assert_eq!(parse_range("bytes=-", 10), None);
        assert_eq!(parse_range("bytes=0-", 0), None, "fichier vide");
        // Bornée à un morceau.
        let big = 100 * CHUNK;
        assert_eq!(parse_range("bytes=0-", big), Some((0, CHUNK - 1)));
    }

    #[test]
    fn seuls_les_fichiers_donnes() {
        let dir = scratch("jetons");
        let video = dir.join("cours.mp4");
        std::fs::write(&video, b"0123456789").unwrap();
        let text = dir.join("notes.txt");
        std::fs::write(&text, b"x").unwrap();
        let media = MediaFiles::new();
        assert!(media.url(&text).is_none(), "pas un fichier montrable");
        assert!(media.url(&dir.join("absent.mp4")).is_none());
        let url = media.url(&video).unwrap();
        assert!(url.starts_with("http://ifmedia.localhost/") && url.ends_with(".mp4"));
        assert_eq!(media.url(&video).unwrap(), url, "même jeton pour le même fichier");
        let request = url.trim_start_matches(MEDIA_ORIGIN);
        assert_eq!(media.path(request), Some(video.clone()));
        assert_eq!(media.path("/0000000000000000.mp4"), None, "jeton inconnu");
        assert_eq!(media.path("/../../Windows/win.ini"), None);
        // Les plus anciens jetons sont oubliés.
        for i in 0..MAX_FILES {
            let p = dir.join(format!("{i}.mp3"));
            std::fs::write(&p, b"x").unwrap();
            media.url(&p).unwrap();
        }
        assert_eq!(media.path(request), None, "oublié après 64 autres");
    }

    #[test]
    fn reponses() {
        let dir = scratch("reponses");
        let video = dir.join("v.mp4");
        std::fs::write(&video, b"0123456789").unwrap();
        let r = respond(&video, Some("bytes=2-4"));
        assert_eq!(r.status, 206);
        assert_eq!(r.body, b"234");
        assert!(r.headers.contains(&("Content-Range", "bytes 2-4/10".into())));
        assert!(r.headers.contains(&("Content-Type", "video/mp4".into())));
        let whole = respond(&video, None);
        assert_eq!((whole.status, whole.body.len()), (200, 10));
        assert_eq!(respond(&video, Some("bytes=20-")).status, 416);
        assert_eq!(respond(&dir.join("absent.mp4"), None).status, 404);
        let empty = dir.join("vide.png");
        std::fs::write(&empty, b"").unwrap();
        assert_eq!(respond(&empty, None).body.len(), 0);
    }
}
