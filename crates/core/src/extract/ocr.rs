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
//! Depuis le jalon 19, la première ligne commence par `ocr2|<langues>|`, puis
//! la clé : `ocr2|fra+eng|C:\cours\scan.pdf|1234|5678|page 3`, ou
//! `…|part word/media/image1.png` pour une image d'un DOCX ou d'un PPTX. Le
//! préfixe `ocr2` change avec la façon de lire (le jalon 19 retourne les pages
//! à l'envers) : les anciennes entrées ne sont plus jamais lues, et la purge
//! les supprime. Avant, les langues étaient ajoutées **à la fin** de la clé, et
//! la purge ne savait pas relire ces clés : elle n'a jamais rien supprimé
//! (son test écrivait la clé sans les langues).
//!
//! # Images à l'envers (jalon 19)
//!
//! Une image tournée de 90° est bien lue par Tesseract, une image à l'envers
//! donne du charabia (essayé au jalon 4 ; `--psm 1` n'y change rien). Chaque
//! lecture écrit aussi la confiance de Tesseract, mot par mot (`tsv`, dans le
//! même passage). Si sa moyenne est sous [`LOW_CONFIDENCE`], on demande
//! l'orientation au modèle `osd` (`--psm 0`). S'il répond 180°, l'image est
//! retournée et relue, et on garde la lecture **la plus confiante** : jamais
//! pire qu'avant. Mesuré sur `tableau_rolle.png` : confiance 91,8 à l'endroit,
//! 32,5 à l'envers.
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

/// En dessous de cette confiance moyenne (0 à 100), on vérifie que l'image
/// n'est pas à l'envers.
pub const LOW_CONFIDENCE: f64 = 60.0;

/// Le début de la première ligne d'une entrée du cache (voir l'en-tête).
const KEY_PREFIX: &str = "ocr2";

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
    /// Pages scannées dont l'image n'est pas dans un format exploitable, et
    /// que Windows n'a pas su rendre non plus (jalon 20).
    pub unsupported_pages: usize,
    /// Échecs de Tesseract (plantage, délai dépassé).
    pub failures: usize,
    /// Images ou pages lues après avoir été retournées (jalon 19).
    pub rotated: usize,
    /// Pages rendues par le moteur PDF de Windows, leur image n'étant pas
    /// décodable par IndexFiles (jalon 20).
    pub rendered_pages: usize,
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
    /// Le modèle `osd` (orientation) est installé.
    osd: bool,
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
            osd: available.contains(&"osd"),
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
            osd: false,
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

    pub(crate) fn note_rendered_page(&self) {
        self.update(|s| s.rendered_pages += 1);
    }

    /// Le texte d'une image donnée par ses octets. `extension` (`png`, `jpg`…)
    /// indique son format à Tesseract ; `key` identifie l'image pour le cache.
    pub fn recognize(&self, image: &[u8], extension: &str, key: &CacheKey) -> Result<String, OcrError> {
        let key = key.line(&self.languages);
        match self.cached_text(&key) {
            Some(known) => known,
            None => self.read_and_store(&key, image, extension),
        }
    }

    /// Comme [`Ocr::recognize`], mais l'image n'est fabriquée (`produce`) que
    /// si le cache ne connaît pas déjà son texte : rendre une page de PDF
    /// coûte cher (jalon 20). `None` : `produce` n'a rien donné.
    pub fn recognize_lazy(
        &self,
        key: &CacheKey,
        produce: impl FnOnce() -> Option<(Vec<u8>, &'static str)>,
    ) -> Option<Result<String, OcrError>> {
        let key = key.line(&self.languages);
        if let Some(known) = self.cached_text(&key) {
            return Some(known);
        }
        let (image, extension) = produce()?;
        Some(self.read_and_store(&key, &image, extension))
    }

    /// Le texte en cache, ou `NotCached` pour un lecteur de cache seul ;
    /// `None` : il faut lancer Tesseract.
    fn cached_text(&self, key: &str) -> Option<Result<String, OcrError>> {
        if let Some(text) = self.cache_read(key) {
            self.update(|s| s.cached += 1);
            return Some(Ok(text));
        }
        self.cache_only.then_some(Err(OcrError::NotCached))
    }

    fn read_and_store(&self, key: &str, image: &[u8], extension: &str) -> Result<String, OcrError> {
        let result = self.run(image, extension);
        match &result {
            Ok(text) => {
                self.update(|s| s.recognized += 1);
                self.cache_write(key, text);
            }
            Err(_) => self.update(|s| s.failures += 1),
        }
        result
    }

    /// Lit l'image ; si la lecture est peu sûre et que l'image est à l'envers,
    /// la retourne et la relit (voir l'en-tête, « Images à l'envers »).
    fn run(&self, image: &[u8], extension: &str) -> Result<String, OcrError> {
        fs::create_dir_all(&self.temp_dir)?;
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let input = self.temp_dir.join(format!("img{n}.{extension}"));
        let flipped = self
            .temp_dir
            .join(format!("img{n}r.{}", flipped_extension(extension)));
        let base = self.temp_dir.join(format!("out{n}"));
        let base_flipped = self.temp_dir.join(format!("out{n}r"));
        let _cleanup = Cleanup(
            [&base, &base_flipped]
                .iter()
                .flat_map(|b| [b.with_extension("txt"), b.with_extension("tsv")])
                .chain([input.clone(), flipped.clone()])
                .collect(),
        );
        fs::write(&input, image)?;
        let first = self.read_image(&input, &base)?;
        if !self.osd || first.words == 0 || first.confidence >= LOW_CONFIDENCE {
            return Ok(first.text);
        }
        if self.orientation(&input) != Some(180) || !flip_180(image, extension, &input, &flipped) {
            return Ok(first.text);
        }
        match self.read_image(&flipped, &base_flipped) {
            Ok(second) if second.confidence > first.confidence => {
                self.update(|s| s.rotated += 1);
                Ok(second.text)
            }
            _ => Ok(first.text),
        }
    }

    /// Une lecture : le texte, et la confiance moyenne de ses mots.
    fn read_image(&self, input: &Path, base: &Path) -> Result<Reading, OcrError> {
        let mut command = low_priority(Command::new(&self.exe));
        command
            .arg(input)
            .arg(base)
            .args(["-l", &self.languages, "--psm", "3", "txt", "tsv"]);
        run_tesseract(command)?;
        let text = String::from_utf8_lossy(&fs::read(base.with_extension("txt"))?).into_owned();
        // Sans `tsv` (Tesseract très ancien), la confiance est inconnue : on
        // la suppose bonne, comme avant le jalon 19.
        let (words, confidence) = fs::read(base.with_extension("tsv"))
            .map(|tsv| mean_confidence(&String::from_utf8_lossy(&tsv)))
            .unwrap_or((0, 100.0));
        Ok(Reading {
            text,
            words,
            confidence,
        })
    }

    /// L'angle dont il faudrait tourner l'image d'après le modèle `osd`, ou
    /// `None` (trop peu de texte pour le dire, ou échec).
    fn orientation(&self, input: &Path) -> Option<u32> {
        let mut command = low_priority(Command::new(&self.exe));
        command.arg(input).arg("-").args(["-l", "osd", "--psm", "0"]);
        let stdout = run_tesseract(command).ok()?;
        parse_rotate(&String::from_utf8_lossy(&stdout))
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

/// Une lecture de Tesseract.
struct Reading {
    text: String,
    /// Mots reconnus (ceux qui ont une confiance).
    words: usize,
    /// Leur confiance moyenne, de 0 à 100.
    confidence: f64,
}

/// Lance Tesseract (priorité basse, un thread, délai maximal) et rend sa
/// sortie standard.
fn run_tesseract(mut command: Command) -> Result<Vec<u8>, OcrError> {
    use std::io::Read;
    let mut child = command
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    // La sortie standard est lue par un thread à part : un tube plein
    // bloquerait Tesseract, et la boucle ci-dessous attendrait le délai.
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(s) = stdout.as_mut() {
            let _ = s.take(1 << 20).read_to_end(&mut out);
        }
        out
    });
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
    let out = reader.join().unwrap_or_default();
    if !status.success() {
        let code = status
            .code()
            .map_or_else(|| "inconnu".to_string(), |c| c.to_string());
        return Err(OcrError::Failed(format!(
            "Tesseract a renvoyé le code {code} (image illisible ?)"
        )));
    }
    Ok(out)
}

/// Le nombre de mots et leur confiance moyenne, d'après la sortie `tsv` de
/// Tesseract (`level … conf text` : 12 colonnes, -1 pour ce qui n'est pas un
/// mot).
fn mean_confidence(tsv: &str) -> (usize, f64) {
    let (mut words, mut total) = (0usize, 0.0f64);
    for line in tsv.lines().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 12 || cols[11].trim().is_empty() {
            continue;
        }
        if let Ok(conf) = cols[10].trim().parse::<f64>()
            && (0.0..=100.0).contains(&conf)
        {
            words += 1;
            total += conf;
        }
    }
    (words, if words == 0 { 0.0 } else { total / words as f64 })
}

/// `Rotate: 180` dans la sortie de `--psm 0`.
fn parse_rotate(osd: &str) -> Option<u32> {
    osd.lines()
        .find_map(|l| l.trim().strip_prefix("Rotate:"))
        .and_then(|v| v.trim().parse().ok())
}

/// L'extension de l'image retournée : les images PNM (pages de PDF décodées
/// par IndexFiles) restent en PNM, les autres sont réécrites en PNG.
fn flipped_extension(extension: &str) -> &'static str {
    if extension == "pnm" { "pnm" } else { "png" }
}

/// Retourne l'image de 180° dans `output`. Les PNM sont retournés ici, sans
/// bibliothèque ; les autres formats par GDI+ (Windows). `false` si le format
/// n'est pas pris en charge (JPEG 2000, WebP…).
fn flip_180(image: &[u8], extension: &str, input: &Path, output: &Path) -> bool {
    match extension {
        "pnm" => flip_pnm(image).is_some_and(|out| fs::write(output, out).is_ok()),
        #[cfg(windows)]
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "gif" => {
            crate::watch::win32::rotate_image_180(input, output)
        }
        _ => {
            let _ = (input, output);
            false
        }
    }
}

/// Un PNM binaire (`P4` noir et blanc, `P5` gris, `P6` couleur) retourné de
/// 180° : l'ordre des pixels inversé. Un `P4` devient un `P5` (un octet par
/// pixel), plus simple à retourner qu'un bit par pixel.
pub fn flip_pnm(pnm: &[u8]) -> Option<Vec<u8>> {
    // En-tête : 3 champs (P4) ou 4 (P5, P6), séparés par des blancs.
    let fields = if pnm.starts_with(b"P4") { 3 } else { 4 };
    let mut values: Vec<usize> = Vec::new();
    let mut pos = 2;
    let magic = pnm.get(..2)?;
    while values.len() < fields - 1 {
        while pnm.get(pos)?.is_ascii_whitespace() {
            pos += 1;
        }
        let start = pos;
        while pnm.get(pos)?.is_ascii_digit() {
            pos += 1;
        }
        values.push(std::str::from_utf8(&pnm[start..pos]).ok()?.parse().ok()?);
    }
    pos += 1; // un seul blanc avant les pixels
    let (w, h) = (values[0], values[1]);
    let pixels = pnm.get(pos..)?;
    match magic {
        b"P5" | b"P6" => {
            let size = if magic == b"P6" { 3 } else { 1 };
            let len = w.checked_mul(h)?.checked_mul(size)?;
            let pixels = pixels.get(..len)?;
            let mut out = pnm[..pos].to_vec();
            out.reserve(len);
            for px in pixels.chunks_exact(size).rev() {
                out.extend_from_slice(px);
            }
            Some(out)
        }
        b"P4" => {
            let row = w.div_ceil(8);
            let pixels = pixels.get(..row.checked_mul(h)?)?;
            let mut out = format!("P5\n{w} {h}\n255\n").into_bytes();
            out.reserve(w.checked_mul(h)?);
            for y in (0..h).rev() {
                for x in (0..w).rev() {
                    let bit = pixels[y * row + x / 8] >> (7 - x % 8) & 1;
                    // PBM : 1 = noir.
                    out.push(if bit == 1 { 0 } else { 255 });
                }
            }
            Some(out)
        }
        _ => None,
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
        let page = page.map_or(String::new(), |p| format!("|page {p}"));
        CacheKey(format!("{}{page}", Self::file(path, stamp)))
    }

    /// Une image à l'intérieur d'un document (jalon 19) : `part` est son nom
    /// dans l'archive (`word/media/image1.png`).
    pub fn part(path: &Path, stamp: FileStamp, part: &str) -> Self {
        let part = part.replace(['|', '\n', '\r'], "_");
        CacheKey(format!("{}|part {part}", Self::file(path, stamp)))
    }

    fn file(path: &Path, stamp: FileStamp) -> String {
        // Pas de saut de ligne dans la clé : elle occupe la 1re ligne du fichier.
        let path = path.to_string_lossy().replace(['\n', '\r'], " ");
        format!("{path}|{}|{}", stamp.size, stamp.modified_ns)
    }

    /// La première ligne de l'entrée du cache : préfixe, langues, clé.
    fn line(&self, languages: &str) -> String {
        format!("{KEY_PREFIX}|{languages}|{}", self.0)
    }

    /// Le fichier et son état, relus depuis la première ligne d'une entrée du
    /// cache, et vrai si l'entrée est du format courant (`ocr2|…`). Une ligne
    /// plus ancienne (`chemin|taille|date[|page N]|langues`) est encore
    /// comprise, pour que la purge la retrouve. On découpe par la droite.
    fn parse(line: &str) -> Option<(PathBuf, FileStamp, bool)> {
        let (key, current) = match line.strip_prefix(KEY_PREFIX).and_then(|r| r.strip_prefix('|')) {
            Some(rest) => (rest.split_once('|')?.1, true),
            // Ancien format : les langues à la fin.
            None => (line.rsplit_once('|')?.0, false),
        };
        let key = match key.rsplit_once("|part ") {
            Some((rest, _)) => rest,
            None => key,
        };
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
            current,
        ))
    }
}

/// Supprime du cache les entrées des fichiers de `root` qui n'existent plus
/// ou qui ont changé depuis (jalon 5), et celles d'un format plus ancien
/// (jalon 19 : plus jamais lues). Renvoie le nombre d'entrées supprimées.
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
        let Some((source, stamp, current)) = CacheKey::parse(key.trim_end_matches(['\n', '\r'])) else {
            continue;
        };
        if !source.starts_with(root) {
            continue;
        }
        let stale = !current
            || match fs::metadata(&source) {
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
#[cfg_attr(not(windows), allow(unused_mut))]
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
        let a = CacheKey::new(Path::new("C:\\x\\scan.pdf"), stamp, Some(3));
        assert_eq!(a.0, "C:\\x\\scan.pdf|10|42|page 3");
        assert_eq!(a.line("fra+eng"), "ocr2|fra+eng|C:\\x\\scan.pdf|10|42|page 3");
        assert!(!CacheKey::new(Path::new("a\nb"), stamp, None).0.contains('\n'));
        let p = CacheKey::part(Path::new("C:\\x\\cours.docx"), stamp, "word/media/a|b.png");
        assert_eq!(p.0, "C:\\x\\cours.docx|10|42|part word/media/a_b.png");
    }

    #[test]
    fn cle_relue() {
        let stamp = FileStamp {
            size: 10,
            modified_ns: 42,
        };
        let path = Path::new("C:\\x|y\\scan.pdf");
        for key in [
            CacheKey::new(path, stamp, None),
            CacheKey::new(path, stamp, Some(3)),
            CacheKey::part(path, stamp, "ppt/media/image2.jpeg"),
        ] {
            let line = key.line("fra+eng");
            assert_eq!(
                CacheKey::parse(&line),
                Some((path.to_path_buf(), stamp, true)),
                "{line}"
            );
        }
        // Lignes écrites avant le jalon 19 : langues à la fin.
        assert_eq!(
            CacheKey::parse("C:\\x\\scan.pdf|10|42|page 3|fra+eng"),
            Some((PathBuf::from("C:\\x\\scan.pdf"), stamp, false))
        );
        assert_eq!(
            CacheKey::parse("C:\\x\\a.png|10|42|eng"),
            Some((PathBuf::from("C:\\x\\a.png"), stamp, false))
        );
        assert_eq!(CacheKey::parse("pas une clé"), None);
        assert_eq!(CacheKey::parse("a|b|c"), None);
    }

    #[test]
    fn confiance_et_orientation() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                   1\t1\t0\t0\t0\t0\t0\t0\t100\t100\t-1\t\n\
                   5\t1\t1\t1\t1\t1\t0\t0\t10\t10\t90\tLe\n\
                   5\t1\t1\t1\t1\t2\t0\t0\t10\t10\t70\tthéorème\n\
                   5\t1\t1\t1\t1\t3\t0\t0\t10\t10\t95\t \n";
        let (words, conf) = mean_confidence(tsv);
        assert_eq!(words, 2, "lignes de structure et mots vides ignorés");
        assert!((conf - 80.0).abs() < 1e-9);
        assert_eq!(mean_confidence("level\n"), (0, 0.0));
        let osd = "Page number: 0\nOrientation in degrees: 180\nRotate: 180\nOrientation confidence: 1.94\n";
        assert_eq!(parse_rotate(osd), Some(180));
        assert_eq!(parse_rotate("Rotate: 0\r\n"), Some(0));
        assert_eq!(parse_rotate("Too few characters"), None);
    }

    #[test]
    fn pnm_retourne() {
        // Gris 3 × 2 : 1 2 3 / 4 5 6 → 6 5 4 / 3 2 1.
        let pgm = b"P5\n3 2\n255\n\x01\x02\x03\x04\x05\x06";
        assert_eq!(flip_pnm(pgm).unwrap(), b"P5\n3 2\n255\n\x06\x05\x04\x03\x02\x01");
        // Couleur 2 × 1 : les pixels (3 octets) gardent leur ordre interne.
        let ppm = b"P6\n2 1\n255\nabcdef";
        assert_eq!(flip_pnm(ppm).unwrap(), b"P6\n2 1\n255\ndefabc");
        // Noir et blanc 3 × 1 (bits 1 0 0, ligne complétée à un octet) :
        // devient un gris 0 255 255 retourné → 255 255 0.
        let pbm = b"P4\n3 1\n\x80";
        assert_eq!(flip_pnm(pbm).unwrap(), b"P5\n3 1\n255\n\xff\xff\x00");
        // Tronqué ou inconnu : rien.
        assert_eq!(flip_pnm(b"P5\n3 2\n255\n\x01"), None);
        assert_eq!(flip_pnm(b"P3\n1 1\n255\n0 0 0"), None);
        assert_eq!(flip_pnm(b""), None);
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
        // Écrites comme `cache_write` les écrit : préfixe et langues en tête.
        for (name, key) in &entries {
            fs::write(cache.join(name), format!("{}\ntexte", key.line("fra+eng"))).unwrap();
        }
        // Une entrée d'avant le jalon 19, d'un fichier inchangé : supprimée
        // (plus jamais lue) ; la même d'un autre dossier reste.
        let stamp = stamp_of(&kept);
        let old = format!(
            "{}|{}|{}|fra+eng\ntexte",
            kept.display(),
            stamp.size,
            stamp.modified_ns
        );
        fs::write(cache.join("5.txt"), old).unwrap();
        fs::write(cache.join("6.txt"), "Z:\\ailleurs\\x.png|1|2|fra+eng\ntexte").unwrap();
        assert_eq!(purge_cache(&cache, &root), 3);
        assert!(!cache.join("5.txt").exists(), "ancien format");
        assert!(cache.join("6.txt").exists());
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
