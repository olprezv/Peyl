//! OCR avec Tesseract, lancé comme **programme séparé** (`tesseract.exe`).
//!
//! # Pourquoi un sous-processus
//!
//! Tesseract est écrit en C++. Lié directement dans IndexFiles, un plantage
//! sur une image piégée ferait tomber tout l'indexeur. En sous-processus :
//! - un plantage ou un blocage ne touche que lui (délai maximal, puis arrêt) ;
//! - il tourne en **priorité basse** et sur **un seul thread**
//!   (`OMP_THREAD_LIMIT=1`), pour laisser la machine utilisable ;
//! - aucune compilation C++ à faire sous Windows.
//!
//! Tesseract n'ouvre aucune connexion réseau : l'OCR reste 100 % local.
//!
//! # Cache
//!
//! L'OCR d'une image prend une à plusieurs secondes, contre quelques
//! millisecondes pour un fichier texte. Tant que l'indexation recommence tout
//! (jusqu'au jalon 5), refaire l'OCR à chaque fois serait rédhibitoire. Le
//! texte reconnu est donc gardé dans `<dossier d'index>/ocr-cache/`, un
//! fichier par image (ou par page scannée), dont le nom est une empreinte de
//! la clé `(chemin, taille, date de modification, page, langues)`. La clé
//! complète est recopiée en première ligne du fichier et vérifiée à la
//! lecture : deux clés qui auraient la même empreinte ne se confondent pas.
//!
//! # Fichiers temporaires
//!
//! L'image est recopiée sous un nom ASCII dans un dossier temporaire avant
//! d'être passée à Tesseract : sous Windows, un chemin avec des accents ou des
//! caractères non latins n'est pas toujours lu correctement par ses
//! bibliothèques d'images.

use std::cell::Cell;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::index::FileStamp;

/// Délai maximal pour une image : au-delà, Tesseract est arrêté.
const TIMEOUT: Duration = Duration::from_secs(120);

/// Emplacements habituels, essayés après `INDEXFILES_TESSERACT` et le `PATH`.
const COMMON_LOCATIONS: &[&str] = &[
    r"D:\Programs\Tesseract-OCR\tesseract.exe",
    r"C:\Program Files\Tesseract-OCR\tesseract.exe",
    r"C:\Program Files (x86)\Tesseract-OCR\tesseract.exe",
];

#[derive(Debug)]
pub enum OcrError {
    NotFound,
    NoLanguage,
    Io(std::io::Error),
    Failed(String),
    Timeout,
    /// Lecture du cache seule ([`Ocr::cache_reader`]) : ce texte n'y est pas.
    NotCached,
}

impl fmt::Display for OcrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OcrError::NotFound => write!(
                f,
                "Tesseract introuvable (passe --tesseract <chemin> ou définis INDEXFILES_TESSERACT)"
            ),
            OcrError::NoLanguage => write!(f, "Tesseract n'a ni le modèle « fra » ni le modèle « eng »"),
            OcrError::Io(e) => write!(f, "OCR : {e}"),
            OcrError::Failed(why) => write!(f, "OCR en échec : {why}"),
            OcrError::Timeout => write!(f, "OCR interrompu après {} s", TIMEOUT.as_secs()),
            OcrError::NotCached => write!(f, "texte reconnu absent du cache OCR"),
        }
    }
}

impl std::error::Error for OcrError {}

impl From<std::io::Error> for OcrError {
    fn from(e: std::io::Error) -> Self {
        OcrError::Io(e)
    }
}

/// Ce qu'a fait l'OCR pendant une indexation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OcrStats {
    /// Images ou pages passées réellement à Tesseract.
    pub recognized: usize,
    /// Images ou pages dont le texte venait du cache.
    pub cached: usize,
    /// Pages scannées dont l'image n'est pas dans un format exploitable.
    pub unsupported_pages: usize,
    /// Échecs de Tesseract (plantage, délai dépassé).
    pub failures: usize,
}

/// Cherche `tesseract.exe` : chemin explicite, puis `INDEXFILES_TESSERACT`,
/// puis le `PATH`, puis les emplacements habituels.
pub fn locate(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return p.is_file().then(|| p.to_path_buf());
    }
    if let Some(p) = std::env::var_os("INDEXFILES_TESSERACT").map(PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    let exe = if cfg!(windows) {
        "tesseract.exe"
    } else {
        "tesseract"
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(exe);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    COMMON_LOCATIONS.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// Un Tesseract prêt à l'emploi.
pub struct Ocr {
    exe: PathBuf,
    /// `fra+eng`, ou la partie disponible.
    languages: String,
    cache_dir: Option<PathBuf>,
    temp_dir: PathBuf,
    stats: Cell<OcrStats>,
    /// Ne jamais lancer Tesseract : seulement lire le cache.
    cache_only: bool,
}

/// Numérote les fichiers temporaires et les instances d'`Ocr` du processus.
static COUNTER: AtomicU64 = AtomicU64::new(0);

impl Ocr {
    /// Prépare l'OCR : vérifie que Tesseract répond et quelles langues il a.
    pub fn new(exe: PathBuf, cache_dir: Option<PathBuf>) -> Result<Self, OcrError> {
        let output = low_priority(Command::new(&exe))
            .arg("--list-langs")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        let listed = String::from_utf8_lossy(&output.stdout);
        let available: Vec<&str> = listed.lines().skip(1).map(str::trim).collect();
        let languages: Vec<&str> = ["fra", "eng"]
            .into_iter()
            .filter(|l| available.contains(l))
            .collect();
        if languages.is_empty() {
            return Err(OcrError::NoLanguage);
        }
        // Un dossier par instance : à sa destruction, une instance supprime son
        // dossier sans toucher à celui d'une autre (tests en parallèle, ou
        // deux indexations dans le même processus).
        let instance = COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp_dir = std::env::temp_dir().join(format!("indexfiles-ocr-{}-{instance}", std::process::id()));
        Ok(Ocr {
            exe,
            languages: languages.join("+"),
            cache_dir,
            temp_dir,
            stats: Cell::new(OcrStats::default()),
            cache_only: false,
        })
    }

    /// Un OCR qui ne lance **jamais** Tesseract : il ne fait que relire le
    /// cache. Sert à réextraire un document pour en montrer un extrait (voir
    /// [`crate::snippet`]) : relancer l'OCR à chaque recherche coûterait des
    /// secondes, et un texte reconnu différemment décalerait les positions.
    /// `languages` doit être celui de l'OCR qui a indexé
    /// ([`Ocr::languages`]) : il fait partie de la clé du cache.
    pub fn cache_reader(cache_dir: PathBuf, languages: String) -> Self {
        Ocr {
            exe: PathBuf::new(),
            languages,
            cache_dir: Some(cache_dir),
            temp_dir: PathBuf::new(),
            stats: Cell::new(OcrStats::default()),
            cache_only: true,
        }
    }

    pub fn languages(&self) -> &str {
        &self.languages
    }

    pub fn stats(&self) -> OcrStats {
        self.stats.get()
    }

    fn update(&self, f: impl FnOnce(&mut OcrStats)) {
        let mut s = self.stats.get();
        f(&mut s);
        self.stats.set(s);
    }

    pub(crate) fn note_unsupported_page(&self) {
        self.update(|s| s.unsupported_pages += 1);
    }

    /// Le texte d'une image donnée par ses octets. `extension` (`png`, `jpg`…)
    /// indique son format à Tesseract ; `key` identifie l'image pour le cache.
    pub fn recognize(&self, image: &[u8], extension: &str, key: &CacheKey) -> Result<String, OcrError> {
        let key = format!("{}|{}", key.0, self.languages);
        if let Some(text) = self.cache_read(&key) {
            self.update(|s| s.cached += 1);
            return Ok(text);
        }
        if self.cache_only {
            return Err(OcrError::NotCached);
        }
        let result = self.run(image, extension);
        match &result {
            Ok(text) => {
                self.update(|s| s.recognized += 1);
                self.cache_write(&key, text);
            }
            Err(_) => self.update(|s| s.failures += 1),
        }
        result
    }

    fn run(&self, image: &[u8], extension: &str) -> Result<String, OcrError> {
        fs::create_dir_all(&self.temp_dir)?;
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let input = self.temp_dir.join(format!("img{n}.{extension}"));
        let output_base = self.temp_dir.join(format!("out{n}"));
        let output = output_base.with_extension("txt");
        let _cleanup = Cleanup(vec![input.clone(), output.clone()]);
        fs::write(&input, image)?;

        let mut child = low_priority(Command::new(&self.exe))
            .arg(&input)
            .arg(&output_base)
            .args(["-l", &self.languages, "--psm", "3"])
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() > TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Err(OcrError::Timeout);
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if !status.success() {
            let code = status
                .code()
                .map_or_else(|| "inconnu".to_string(), |c| c.to_string());
            return Err(OcrError::Failed(format!(
                "Tesseract a renvoyé le code {code} (image illisible ?)"
            )));
        }
        let bytes = fs::read(&output)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn cache_path(&self, key: &str) -> Option<PathBuf> {
        let dir = self.cache_dir.as_ref()?;
        Some(dir.join(format!("{:016x}.txt", fnv1a(key.as_bytes()))))
    }

    fn cache_read(&self, key: &str) -> Option<String> {
        let text = fs::read_to_string(self.cache_path(key)?).ok()?;
        let (stored_key, body) = text.split_once('\n')?;
        (stored_key == key).then(|| body.to_string())
    }

    /// Écriture atomique (fichier temporaire puis renommage) : un arrêt
    /// brutal ne laisse jamais une entrée à moitié écrite.
    fn cache_write(&self, key: &str, text: &str) {
        let Some(path) = self.cache_path(key) else { return };
        let Some(dir) = path.parent() else { return };
        if fs::create_dir_all(dir).is_err() {
            return;
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        if fs::write(&tmp, format!("{key}\n{text}")).is_ok() && fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
}

impl Drop for Ocr {
    fn drop(&mut self) {
        if self.cache_only {
            return;
        }
        let _ = fs::remove_dir_all(&self.temp_dir);
    }
}

/// Supprime les fichiers temporaires d'un appel, même en cas d'erreur.
struct Cleanup(Vec<PathBuf>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}

/// L'identité d'une image pour le cache : sans elle, impossible de savoir si
/// le texte gardé correspond encore au fichier.
pub struct CacheKey(String);

impl CacheKey {
    pub fn new(path: &Path, stamp: FileStamp, page: Option<u32>) -> Self {
        // Pas de saut de ligne dans la clé : elle occupe la 1re ligne du fichier.
        let path = path.to_string_lossy().replace(['\n', '\r'], " ");
        let page = page.map_or(String::new(), |p| format!("|page {p}"));
        CacheKey(format!("{path}|{}|{}{page}", stamp.size, stamp.modified_ns))
    }
}

impl CacheKey {
    /// Le fichier et son état, relus depuis une clé (`chemin|taille|date`,
    /// suivi éventuellement de `|page N`). Le chemin peut contenir des `|` :
    /// on découpe donc par la droite.
    fn parse(key: &str) -> Option<(PathBuf, FileStamp)> {
        let key = match key.rsplit_once("|page ") {
            Some((rest, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => rest,
            _ => key,
        };
        let (rest, modified) = key.rsplit_once('|')?;
        let (path, size) = rest.rsplit_once('|')?;
        Some((
            PathBuf::from(path),
            FileStamp {
                size: size.parse().ok()?,
                modified_ns: modified.parse().ok()?,
            },
        ))
    }
}

/// Supprime du cache les entrées des fichiers de `root` qui n'existent plus
/// ou qui ont changé depuis (jalon 5). Renvoie le nombre d'entrées supprimées.
///
/// Prudence : rien n'est supprimé si `root` est introuvable (disque
/// débranché), ni pour un fichier qu'on n'arrive pas à interroger pour une
/// autre raison qu'« absent ». Les entrées d'autres dossiers sont laissées :
/// on ne sait pas si ces dossiers seront réindexés.
pub fn purge_cache(cache_dir: &Path, root: &Path) -> usize {
    use std::io::BufRead;

    if !root.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "txt") {
            continue;
        }
        // Seule la première ligne (la clé) est lue.
        let Ok(file) = fs::File::open(&path) else { continue };
        let mut key = String::new();
        if std::io::BufReader::new(file).read_line(&mut key).is_err() {
            continue;
        }
        let Some((source, stamp)) = CacheKey::parse(key.trim_end_matches(['\n', '\r'])) else {
            continue;
        };
        if !source.starts_with(root) {
            continue;
        }
        let stale = match fs::metadata(&source) {
            Ok(meta) => FileStamp::from_metadata(&meta) != stamp,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        if stale && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// FNV-1a 64 bits : une empreinte simple et rapide, suffisante pour nommer
/// des fichiers de cache (la clé complète est vérifiée à la lecture).
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Sous Windows : priorité « inférieure à la normale » et pas de fenêtre de
/// console qui clignote à chaque image.
fn low_priority(mut command: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empreinte_connue() {
        // Valeurs de référence de FNV-1a 64 bits.
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn cle_de_cache() {
        let stamp = FileStamp {
            size: 10,
            modified_ns: 42,
        };
        let a = CacheKey::new(Path::new("C:\\x\\scan.pdf"), stamp, Some(3)).0;
        assert_eq!(a, "C:\\x\\scan.pdf|10|42|page 3");
        assert!(!CacheKey::new(Path::new("a\nb"), stamp, None).0.contains('\n'));
    }

    #[test]
    fn cle_relue() {
        let stamp = FileStamp {
            size: 10,
            modified_ns: 42,
        };
        for page in [None, Some(3)] {
            let key = CacheKey::new(Path::new("C:\\x|y\\scan.pdf"), stamp, page).0;
            assert_eq!(
                CacheKey::parse(&key),
                Some((PathBuf::from("C:\\x|y\\scan.pdf"), stamp)),
                "{key}"
            );
        }
        assert_eq!(CacheKey::parse("pas une clé"), None);
        assert_eq!(CacheKey::parse("a|b|c"), None);
    }

    #[test]
    fn purge_du_cache() {
        let base = std::env::temp_dir().join(format!("indexfiles-ocr-purge-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("dossier");
        let cache = base.join("cache");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let kept = root.join("garde.png");
        let changed = root.join("modifie.png");
        fs::write(&kept, b"image").unwrap();
        fs::write(&changed, b"image").unwrap();
        let stamp_of = |p: &Path| FileStamp::from_metadata(&fs::metadata(p).unwrap());
        let entries = [
            ("1.txt", CacheKey::new(&kept, stamp_of(&kept), None)),
            ("2.txt", CacheKey::new(&changed, FileStamp::default(), None)),
            (
                "3.txt",
                CacheKey::new(&root.join("supprime.png"), FileStamp::default(), Some(1)),
            ),
            (
                "4.txt",
                CacheKey::new(Path::new("Z:\\ailleurs\\x.png"), FileStamp::default(), None),
            ),
        ];
        for (name, key) in &entries {
            fs::write(cache.join(name), format!("{}\ntexte", key.0)).unwrap();
        }
        assert_eq!(purge_cache(&cache, &root), 2);
        assert!(cache.join("1.txt").exists());
        assert!(!cache.join("2.txt").exists(), "fichier modifié depuis");
        assert!(!cache.join("3.txt").exists(), "fichier supprimé");
        assert!(cache.join("4.txt").exists(), "autre dossier : on n'y touche pas");
        // Dossier introuvable : rien n'est supprimé.
        assert_eq!(purge_cache(&cache, &base.join("absent")), 0);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn introuvable_si_chemin_explicite_absent() {
        assert_eq!(locate(Some(Path::new("Z:\\nulle\\part\\tesseract.exe"))), None);
    }
}
