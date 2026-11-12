//! Index persistant sur disque (jalon 2).
//!
//! # Fichiers d'un dossier d'index
//!
//! ```text
//! <dossier d'index>/
//! ├── MANIFEST              quel segment est l'index courant (génération)
//! └── seg_00000003.ixf      un index complet, immuable (voir `segment`)
//! ```
//!
//! # Écriture sûre, même en cas de crash
//!
//! 1. le segment est écrit sous un nom temporaire, forcé sur le disque
//!    (`fsync`), puis renommé ;
//! 2. le nouveau `MANIFEST` est écrit à côté (`MANIFEST.tmp`), forcé sur le
//!    disque, puis **renommé par-dessus l'ancien**. Le renommage remplace le
//!    fichier d'un seul coup : après un crash, on trouve soit l'ancien
//!    manifeste, soit le nouveau, jamais un mélange ;
//! 3. seulement ensuite, les anciens segments et fichiers temporaires sont
//!    supprimés.
//!
//! Un crash entre 1 et 2 laisse un segment orphelin, que personne ne lit et
//! que l'écriture suivante supprime. La lecture, elle, ne supprime jamais
//! rien : elle pourrait tomber sur le fichier qu'un indexeur est en train
//! d'écrire.
//!
//! # Lecture
//!
//! Le segment est lu **en entier en mémoire**, puis décodé à la demande :
//! seule la table des documents est décodée à l'ouverture. On n'utilise pas
//! `mmap` : sous Windows, un fichier projeté en mémoire ne peut être ni
//! supprimé ni remplacé, ce qui bloquerait le remplacement des segments
//! pendant qu'une recherche tourne (jalon 5).

mod crc32;
pub mod segment;
pub mod strtable;
pub mod varint;

use std::fmt;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::analysis::QueryToken;
use crate::index::{DocId, DocMeta, InMemoryIndex, IndexRead, TermId};
use segment::{Layout, TermPostings};
use strtable::Table;
use varint::Cursor;

pub use crc32::crc32;

const MANIFEST: &str = "MANIFEST";
const MANIFEST_TMP: &str = "MANIFEST.tmp";
const MANIFEST_MAGIC: &[u8; 8] = b"IXFMAN\r\n";
const MANIFEST_VERSION: u32 = 1;

#[derive(Debug)]
pub enum StoreError {
    Io(std::io::Error),
    /// Aucun index dans ce dossier (pas de `MANIFEST`).
    NotFound(PathBuf),
    /// Fichier abîmé ou incohérent.
    Corrupt(String),
    /// Fichier écrit par une autre version du programme (plus ancienne ou
    /// plus récente).
    UnsupportedVersion(u32),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io(e) => write!(f, "{e}"),
            StoreError::NotFound(dir) => write!(f, "aucun index dans « {} »", dir.display()),
            StoreError::Corrupt(why) => write!(f, "index abîmé : {why}"),
            StoreError::UnsupportedVersion(v) if *v < segment::VERSION => write!(
                f,
                "index créé par une version précédente (format {v}, attendu {}) : relance « indexfiles index <dossier> »",
                segment::VERSION
            ),
            StoreError::UnsupportedVersion(v) => write!(f, "format d'index inconnu (version {v})"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e)
    }
}

pub(crate) fn corrupt(why: &str) -> StoreError {
    StoreError::Corrupt(why.to_string())
}

/// Le dossier d'index par défaut : `%LOCALAPPDATA%\IndexFiles\index` sous
/// Windows (dans le profil de l'utilisateur, jamais dans les dossiers indexés).
pub fn default_index_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("IndexFiles").join("index")
}

/// Ce que dit le `MANIFEST` : la génération courante et son segment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Manifest {
    generation: u64,
    segment: String,
}

impl Manifest {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MANIFEST_MAGIC);
        out.extend_from_slice(&MANIFEST_VERSION.to_le_bytes());
        out.extend_from_slice(&self.generation.to_le_bytes());
        varint::put(&mut out, self.segment.len() as u64);
        out.extend_from_slice(self.segment.as_bytes());
        let crc = crc32(&out);
        out.extend_from_slice(&crc.to_le_bytes());
        out
    }

    fn decode(bytes: &[u8]) -> Result<Manifest, StoreError> {
        if bytes.len() < 4 {
            return Err(corrupt("manifeste trop court"));
        }
        let (body, crc) = bytes.split_at(bytes.len() - 4);
        if crc32(body) != u32::from_le_bytes(crc.try_into().unwrap()) {
            return Err(corrupt("manifeste abîmé (CRC)"));
        }
        let mut cursor = Cursor::new(body);
        if cursor.bytes(8)? != MANIFEST_MAGIC {
            return Err(corrupt("signature de manifeste absente"));
        }
        let version = cursor.u32_le()?;
        if version != MANIFEST_VERSION {
            return Err(StoreError::UnsupportedVersion(version));
        }
        let generation = cursor.u64_le()?;
        let len = cursor.varint_usize()?;
        let segment = std::str::from_utf8(cursor.bytes(len)?)
            .map_err(|_| corrupt("nom de segment invalide"))?
            .to_string();
        // Le nom ne doit désigner qu'un fichier du dossier d'index.
        if segment.is_empty() || segment.contains(['/', '\\', ':']) || segment.starts_with('.') {
            return Err(corrupt("nom de segment invalide"));
        }
        if !cursor.is_empty() {
            return Err(corrupt("octets inattendus dans le manifeste"));
        }
        Ok(Manifest { generation, segment })
    }

    fn read(dir: &Path) -> Result<Manifest, StoreError> {
        match with_retry(|| fs::read(dir.join(MANIFEST))) {
            Ok(bytes) => Manifest::decode(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(StoreError::NotFound(dir.to_path_buf()))
            }
            Err(e) => Err(e.into()),
        }
    }
}

fn segment_name(generation: u64) -> String {
    format!("seg_{generation:08}.ixf")
}

/// La génération d'un nom de segment (`seg_00000003.ixf` → 3). Strict : que
/// des chiffres ASCII entre `seg_` et `.ixf`.
fn segment_generation(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("seg_")?.strip_suffix(".ixf")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Réessaie une opération de fichier qui échoue avec « accès refusé ».
///
/// Sous Windows, un fichier qu'un autre processus est en train de remplacer
/// (renommage par-dessus) ou de supprimer alors qu'il est encore ouvert est
/// brièvement inaccessible : l'ouvrir renvoie `ERROR_ACCESS_DENIED` au lieu
/// de l'ancienne ou de la nouvelle version. Cet état dure quelques
/// millisecondes ; on attend un peu et on recommence (au plus ~1 s).
fn with_retry<T>(mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    const ATTEMPTS: u64 = 40;
    let mut attempt = 1;
    loop {
        match op() {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < ATTEMPTS => {
                std::thread::sleep(std::time::Duration::from_millis(attempt.min(50)));
                attempt += 1;
            }
            result => return result,
        }
    }
}

/// Écrit un fichier et attend qu'il soit réellement sur le disque.
fn write_durably(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

/// Bilan d'un enregistrement.
#[derive(Debug, Clone)]
pub struct SaveReport {
    pub generation: u64,
    pub segment_path: PathBuf,
    pub segment_bytes: u64,
}

/// Enregistre `index` (construit à partir de `root`) dans `dir`, en
/// remplaçant l'index précédent de façon atomique.
pub fn save(index: &InMemoryIndex, root: &Path, dir: &Path) -> Result<SaveReport, StoreError> {
    fs::create_dir_all(dir)?;
    // Nouvelle génération : plus grande que celle du manifeste et que tout
    // segment présent (même orphelin), pour ne jamais réutiliser un nom.
    let mut generation = match Manifest::read(dir) {
        Ok(m) => m.generation,
        // Un manifeste illisible sera simplement remplacé.
        Err(_) => 0,
    };
    for entry in fs::read_dir(dir)?.flatten() {
        if let Some(g) = entry.file_name().to_str().and_then(segment_generation) {
            generation = generation.max(g);
        }
    }
    let generation = generation + 1;
    let name = segment_name(generation);
    let bytes = segment::encode(index, root);

    // 1. le segment
    let tmp = dir.join(format!("{name}.tmp"));
    write_durably(&tmp, &bytes)?;
    let segment_path = dir.join(&name);
    with_retry(|| fs::rename(&tmp, &segment_path))?;

    // 2. le manifeste, remplacé d'un seul coup
    let manifest = Manifest {
        generation,
        segment: name.clone(),
    };
    write_durably(&dir.join(MANIFEST_TMP), &manifest.encode())?;
    with_retry(|| fs::rename(dir.join(MANIFEST_TMP), dir.join(MANIFEST)))?;

    // 3. le ménage : tout ce qui n'est pas le segment courant
    cleanup(dir, &name);

    Ok(SaveReport {
        generation,
        segment_path,
        segment_bytes: bytes.len() as u64,
    })
}

/// Supprime les anciens segments et nos fichiers temporaires.
///
/// Seuls les noms que ce programme crée sont touchés (`seg_<chiffres>.ixf`,
/// `seg_<chiffres>.ixf.tmp`, `MANIFEST.tmp`) : `--index-dir` peut désigner
/// n'importe quel dossier, et un `notes.tmp` qui s'y trouverait doit survivre.
/// Les erreurs sont ignorées : un fichier encore ouvert sera supprimé la fois
/// suivante.
fn cleanup(dir: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let stale_segment = segment_generation(name).is_some() && name != keep;
        let our_tmp =
            name == MANIFEST_TMP || name.strip_suffix(".tmp").and_then(segment_generation).is_some();
        if (stale_segment || our_tmp) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Un index rechargé depuis le disque, en lecture seule.
#[derive(Debug)]
pub struct DiskIndex {
    bytes: Vec<u8>,
    layout: Layout,
    root: PathBuf,
    docs: Vec<DocMeta>,
    term_count: usize,
    /// Longueur moyenne des documents (BM25), calculée une fois à l'ouverture.
    avg_doc_len: f64,
    generation: u64,
    segment_path: PathBuf,
}

impl DiskIndex {
    /// Ouvre l'index courant du dossier `dir`.
    ///
    /// Une indexation peut remplacer l'index entre la lecture du manifeste et
    /// celle du segment, et supprimer l'ancien segment au passage. Dans ce cas,
    /// on relit le manifeste, qui désigne alors le nouveau segment.
    pub fn open(dir: &Path) -> Result<DiskIndex, StoreError> {
        const ATTEMPTS: usize = 3;
        let mut previous_generation = None;
        for _ in 0..ATTEMPTS {
            let manifest = Manifest::read(dir)?;
            let segment_path = dir.join(&manifest.segment);
            match with_retry(|| fs::read(&segment_path)) {
                Ok(bytes) => return Self::from_bytes(bytes, manifest.generation, segment_path),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    // Même génération qu'à l'essai précédent : le segment a
                    // vraiment disparu, ce n'est pas une indexation en cours.
                    if previous_generation == Some(manifest.generation) {
                        break;
                    }
                    previous_generation = Some(manifest.generation);
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(corrupt("le segment désigné par le manifeste est absent"))
    }

    /// Ouvre un segment déjà chargé en mémoire (sans manifeste). Sert aux
    /// tests de corruption, qui modifient des octets sans passer par le disque.
    pub fn from_segment_bytes(bytes: Vec<u8>) -> Result<DiskIndex, StoreError> {
        Self::from_bytes(bytes, 0, PathBuf::new())
    }

    fn from_bytes(bytes: Vec<u8>, generation: u64, segment_path: PathBuf) -> Result<DiskIndex, StoreError> {
        let layout = Layout::parse(&bytes)?;
        segment::check_tables(&bytes, &layout)?;
        let (root, docs) = segment::decode_docs(layout.docs(&bytes))?;
        let term_count = Table::parse(layout.terms(&bytes))?.len();
        let total: u64 = docs.iter().map(|d| u64::from(d.token_count)).sum();
        let avg_doc_len = if docs.is_empty() {
            0.0
        } else {
            total as f64 / docs.len() as f64
        };
        Ok(DiskIndex {
            bytes,
            layout,
            root,
            docs,
            term_count,
            avg_doc_len,
            generation,
            segment_path,
        })
    }

    /// Le dossier qui a été indexé.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn docs(&self) -> &[DocMeta] {
        &self.docs
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn segment_path(&self) -> &Path {
        &self.segment_path
    }

    pub fn segment_bytes(&self) -> usize {
        self.bytes.len()
    }

    pub fn term_count(&self) -> usize {
        self.term_count
    }

    pub fn unaccented_count(&self) -> Result<usize, StoreError> {
        Ok(Table::parse(self.layout.unaccented(&self.bytes))?.len())
    }

    fn terms(&self) -> Result<Table<'_>, StoreError> {
        Table::parse(self.layout.terms(&self.bytes))
    }

    fn term_postings(&self, term: TermId) -> Result<TermPostings<'_>, StoreError> {
        let (_, payload) = self.terms()?.nth(term)?;
        TermPostings::locate(payload, self.layout.postings(&self.bytes))
    }

    /// L'ordinal d'un terme (déjà analysé), s'il existe.
    pub fn term_id(&self, term: &str) -> Result<Option<TermId>, StoreError> {
        Ok(self.terms()?.get(term.as_bytes())?.map(|(ordinal, _)| ordinal))
    }
}

impl IndexRead for DiskIndex {
    fn doc_count(&self) -> u32 {
        self.docs.len() as u32
    }

    fn doc(&self, doc: DocId) -> &DocMeta {
        &self.docs[doc as usize]
    }

    fn resolve(&self, token: &QueryToken) -> Result<Vec<TermId>, StoreError> {
        let terms = self.terms()?;
        let unaccented = Table::parse(self.layout.unaccented(&self.bytes))?;
        let mut ids = Vec::new();
        for stem in &token.stems {
            if let Some((ordinal, _)) = terms.get(stem.as_bytes())? {
                ids.push(ordinal);
            }
        }
        for key in &token.unaccented {
            if let Some((_, payload)) = unaccented.get(key.as_bytes())? {
                ids.extend(segment::decode_ordinals(payload, self.term_count)?);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }

    fn doc_ids(&self, term: TermId) -> Result<Vec<DocId>, StoreError> {
        self.term_postings(term)?.doc_ids(self.doc_count())
    }

    fn first_positions(&self, term: TermId, docs: &[DocId]) -> Result<Vec<Option<u32>>, StoreError> {
        self.term_postings(term)?.first_positions(self.doc_count(), docs)
    }

    fn tfs(&self, term: TermId, docs: &[DocId]) -> Result<Vec<u32>, StoreError> {
        self.term_postings(term)?.tfs(self.doc_count(), docs)
    }

    fn positions_in(&self, term: TermId, docs: &[DocId]) -> Result<Vec<Vec<u32>>, StoreError> {
        self.term_postings(term)?.positions_in(self.doc_count(), docs)
    }

    /// Parcours dans l'ordre alphabétique : deux termes voisins partagent
    /// souvent leur début, ce dont profite l'automate de Levenshtein. Un terme
    /// qui ne serait pas de l'UTF-8 valide (fichier abîmé) est ignoré.
    fn for_each_term(&self, f: &mut dyn FnMut(TermId, &str)) -> Result<(), StoreError> {
        self.terms()?.for_each(|ordinal, key, _| {
            if let Ok(term) = std::str::from_utf8(key) {
                f(ordinal, term);
            }
        })
    }

    fn avg_doc_len(&self) -> f64 {
        self.avg_doc_len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifeste_aller_retour() {
        let m = Manifest {
            generation: 42,
            segment: segment_name(42),
        };
        assert_eq!(Manifest::decode(&m.encode()).unwrap(), m);
    }

    #[test]
    fn manifeste_abime_ou_dangereux() {
        let mut bytes = Manifest {
            generation: 1,
            segment: "seg_00000001.ixf".into(),
        }
        .encode();
        bytes[10] ^= 1;
        assert!(matches!(Manifest::decode(&bytes), Err(StoreError::Corrupt(_))));
        assert!(Manifest::decode(&[]).is_err());
        // Un manifeste ne peut pas désigner un fichier hors du dossier.
        let evil = Manifest {
            generation: 1,
            segment: "..\\..\\secret.txt".into(),
        };
        assert!(Manifest::decode(&evil.encode()).is_err());
    }

    #[test]
    fn noms_de_segments() {
        assert_eq!(segment_name(3), "seg_00000003.ixf");
        assert_eq!(segment_generation("seg_00000003.ixf"), Some(3));
        assert_eq!(segment_generation("seg_00000003.ixf.tmp"), None);
        assert_eq!(segment_generation("MANIFEST"), None);
        assert_eq!(segment_generation("seg_+5.ixf"), None);
        assert_eq!(segment_generation("seg_.ixf"), None);
        assert_eq!(segment_generation("seg_12a.ixf"), None);
    }
}
