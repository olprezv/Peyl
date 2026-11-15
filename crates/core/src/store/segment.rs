//! Le fichier « segment » : un index complet, immuable, dans un seul fichier.
//!
//! # Disposition (entiers en little-endian)
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────┐
//! │ EN-TÊTE  16 o : "IXFSEG\r\n" · version u32 · réservé u32     │
//! ├──────────────────────────────────────────────────────────────┤
//! │ POSTINGS    listes de postings compressées, terme par terme  │
//! │ TERMS       vocabulaire trié (table de chaînes)              │
//! │ UNACCENTED  clés sans accents → termes (table de chaînes)    │
//! │ DOCS        racine indexée + table des documents             │
//! ├──────────────────────────────────────────────────────────────┤
//! │ PIED  4 × (position u64 · longueur u64 · CRC-32 u32)         │
//! │       CRC-32 du pied u32 · "IXFEND\r\n"                      │
//! └──────────────────────────────────────────────────────────────┘
//! ```
//!
//! Le pied est à la fin, et pas dans l'en-tête, parce que les sections sont
//! écrites l'une après l'autre : leurs positions ne sont connues qu'à la fin.
//! Le lecteur lit donc d'abord les 92 derniers octets.
//!
//! Les signatures se terminent par `\r\n` (comme celle du PNG) : un outil qui
//! convertirait les fins de ligne abîmerait la signature, et le fichier
//! serait refusé au lieu d'être lu de travers.
//!
//! # POSTINGS : pour chaque terme, dans l'ordre du vocabulaire
//!
//! ```text
//! varint longueur de la partie « documents »
//! documents : pour chaque posting, varint écart de DocId, varint tf
//! positions : pour chaque posting, tf varints (1re position, puis écarts)
//! ```
//!
//! Documents et positions sont séparés : au jalon 3, BM25 n'aura besoin que
//! des documents et des tf, et sautera les positions sans les décoder.
//!
//! # TERMS : charge utile de chaque terme
//!
//! `varint nombre de documents · varint position dans POSTINGS · varint longueur`
//!
//! # UNACCENTED : charge utile de chaque clé
//!
//! `varint nombre de termes · ordinaux des termes (1er, puis écarts)`
//!
//! # DOCS
//!
//! ```text
//! chemin racine · varint nombre de documents
//! pour chaque document :
//!   chemin relatif · u8 langue · varint nb de tokens
//!   u8 unité (0 page, 1 ligne, 2 paragraphe, 3 diapositive)
//!   varint nb d'unités · débuts d'unité (écarts) · varint taille · varint date
//! chemin : u8 0 + varint longueur + UTF-8, ou u8 1 + varint nb + UTF-16 (Windows)
//! ```
//!
//! Les chemins des documents sont stockés **relativement à la racine**, qui
//! n'est écrite qu'une fois : sur 20 000 fichiers, répéter le début du chemin
//! (`C:\Users\…\Cours\`) coûterait des mégaoctets. Un chemin hors de la racine
//! reste absolu, et `racine.join(chemin)` le rend alors tel quel.

use std::borrow::Cow;
use std::fs::File;
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::crc32::{Crc32, crc32};
use super::strtable::{self, Table};
use super::varint::{self, Cursor};
use super::{StoreError, corrupt};
use crate::analysis::Language;
use crate::index::{DocId, DocMeta, FileStamp, InMemoryIndex, TermId};
use crate::location::{LocationMap, UnitKind};

pub const MAGIC: &[u8; 8] = b"IXFSEG\r\n";
pub const MAGIC_END: &[u8; 8] = b"IXFEND\r\n";
/// Version 2 (jalon 4) : unités « paragraphe » (2) et « diapositive » (3).
pub const VERSION: u32 = 2;

const HEADER_LEN: usize = 16;
const SECTION_COUNT: usize = 4;
const FOOTER_LEN: usize = SECTION_COUNT * 20 + 4 + 8;

const POSTINGS: usize = 0;
const TERMS: usize = 1;
const UNACCENTED: usize = 2;
const DOCS: usize = 3;

/// Encode un index en mémoire en un segment complet.
pub fn encode(index: &InMemoryIndex, root: &Path) -> Vec<u8> {
    encode_parts(index, root).into_bytes()
}

/// Comme [`encode`], en morceaux prêts à écrire (voir [`Encoded`]).
pub fn encode_parts(index: &InMemoryIndex, root: &Path) -> Encoded {
    let mut writer = SegmentWriter::in_memory();
    let docs = encode_into(index, root, &mut writer).expect("écriture en mémoire");
    writer.finish(docs)
}

/// Écrit les termes et les clés sans accents de `index` dans `writer` ;
/// renvoie la section DOCS, à passer à `finish`.
pub(crate) fn encode_into<S: PostingsSink>(
    index: &InMemoryIndex,
    root: &Path,
    writer: &mut SegmentWriter<S>,
) -> std::io::Result<Vec<u8>> {
    // Sur disque, l'identifiant d'un terme est son rang dans le vocabulaire
    // trié. `ordinal_of[id mémoire] = rang`.
    let mut by_term: Vec<TermId> = (0..index.term_count() as TermId).collect();
    by_term.sort_unstable_by(|&a, &b| index.term(a).cmp(index.term(b)));
    let mut ordinal_of = vec![0u32; by_term.len()];
    for (ordinal, &id) in by_term.iter().enumerate() {
        ordinal_of[id as usize] = ordinal as u32;
    }

    for &id in &by_term {
        for p in index.postings_by_id(id) {
            writer.add_posting(p.doc, &p.positions);
        }
        writer.finish_term(index.term(id).as_bytes())?;
    }

    let mut keys: Vec<(&str, &[TermId])> = index.unaccented_entries().collect();
    keys.sort_unstable_by_key(|&(key, _)| key);
    for (key, ids) in keys {
        let mut ordinals: Vec<u32> = ids.iter().map(|&id| ordinal_of[id as usize]).collect();
        ordinals.sort_unstable();
        writer.push_unaccented(key.as_bytes(), &ordinals);
    }

    Ok(encode_docs(index.docs().iter(), root))
}

/// Où vont les postings d'un segment en cours d'écriture : en mémoire
/// (`Vec<u8>`), ou directement dans le fichier ([`FileSink`], jalon 8).
pub(crate) trait PostingsSink {
    fn put(&mut self, bytes: &[u8]) -> std::io::Result<()>;
}

impl PostingsSink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.extend_from_slice(bytes);
        Ok(())
    }
}

/// Le fichier du segment, ouvert en écriture : les postings y sont écrits
/// au fur et à mesure, et leur CRC calculé au passage (jalon 8).
pub(crate) struct FileSink {
    out: std::io::BufWriter<File>,
    crc: Crc32,
}

impl PostingsSink for FileSink {
    fn put(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.crc.update(bytes);
        std::io::Write::write_all(&mut self.out, bytes)
    }
}

/// Écriture d'un segment, terme par terme, dans l'ordre alphabétique. Sert à
/// l'index en mémoire ([`encode`]) comme à la fusion de segments (jalon 5),
/// qui ne passe pas par un index en mémoire.
///
/// Les postings (plus de 90 % du fichier) vont dans `sink` dès qu'un terme
/// est complet ; le vocabulaire et les clés sans accents, petits, restent en
/// mémoire jusqu'à la fin. Jusqu'au jalon 7, les postings du segment entier
/// étaient gardés en mémoire avant d'être écrits : une fusion en 100 Mo
/// coûtait 100 Mo de plus au pic de l'indexation.
pub(crate) struct SegmentWriter<S: PostingsSink = Vec<u8>> {
    sink: S,
    /// Octets de postings déjà passés à `sink`.
    postings_len: usize,
    terms: strtable::Writer,
    unaccented: strtable::Writer,
    payload: Vec<u8>,
    term_count: u32,
    /// Le terme en cours : parties « documents » et « positions », nombre
    /// de postings et dernier document.
    docs: Vec<u8>,
    positions: Vec<u8>,
    count: usize,
    previous: Option<DocId>,
}

impl SegmentWriter<Vec<u8>> {
    pub(crate) fn in_memory() -> Self {
        SegmentWriter::with_sink(Vec::new())
    }

    /// Termine le segment, avec sa section DOCS déjà encodée.
    pub(crate) fn finish(self, docs: Vec<u8>) -> Encoded {
        Encoded::new([self.sink, self.terms.finish(), self.unaccented.finish(), docs])
    }
}

impl SegmentWriter<FileSink> {
    /// Crée le fichier `path` et y écrit l'en-tête ; les postings suivront.
    pub(crate) fn create(path: &Path) -> std::io::Result<Self> {
        let mut out = std::io::BufWriter::with_capacity(1 << 20, File::create(path)?);
        std::io::Write::write_all(&mut out, &header())?;
        Ok(SegmentWriter::with_sink(FileSink {
            out,
            crc: Crc32::new(),
        }))
    }

    /// Écrit les dernières sections et le pied, puis attend que le fichier
    /// soit réellement sur le disque.
    pub(crate) fn finish(self, docs: Vec<u8>) -> std::io::Result<()> {
        use std::io::Write;
        let FileSink { mut out, crc } = self.sink;
        let terms = self.terms.finish();
        let unaccented = self.unaccented.finish();
        let footer = footer([
            (self.postings_len, crc.finish()),
            (terms.len(), crc32(&terms)),
            (unaccented.len(), crc32(&unaccented)),
            (docs.len(), crc32(&docs)),
        ]);
        for section in [&terms, &unaccented, &docs, &footer] {
            out.write_all(section)?;
        }
        let file = out.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()
    }
}

impl<S: PostingsSink> SegmentWriter<S> {
    fn with_sink(sink: S) -> Self {
        SegmentWriter {
            sink,
            postings_len: 0,
            terms: strtable::Writer::default(),
            unaccented: strtable::Writer::default(),
            payload: Vec::new(),
            term_count: 0,
            docs: Vec::new(),
            positions: Vec::new(),
            count: 0,
            previous: None,
        }
    }

    /// Ajoute un posting au terme en cours. Les documents arrivent triés.
    pub(crate) fn add_posting(&mut self, doc: DocId, positions: &[u32]) {
        varint::put(&mut self.docs, u64::from(doc - self.previous.unwrap_or(0)));
        varint::put(&mut self.docs, positions.len() as u64);
        self.previous = Some(doc);
        put_deltas(&mut self.positions, positions);
        self.count += 1;
    }

    /// Termine le terme en cours (ses postings partent dans `sink`). Renvoie
    /// son ordinal, ou `None` s'il n'a aucun posting (il n'est pas écrit).
    /// Les termes doivent arriver triés.
    pub(crate) fn finish_term(&mut self, term: &[u8]) -> std::io::Result<Option<u32>> {
        if self.count == 0 {
            return Ok(None);
        }
        let start = self.postings_len;
        self.payload.clear();
        varint::put(&mut self.payload, self.docs.len() as u64);
        self.sink.put(&self.payload)?;
        self.sink.put(&self.docs)?;
        self.sink.put(&self.positions)?;
        self.postings_len += self.payload.len() + self.docs.len() + self.positions.len();

        self.payload.clear();
        varint::put(&mut self.payload, self.count as u64);
        varint::put(&mut self.payload, start as u64);
        varint::put(&mut self.payload, (self.postings_len - start) as u64);
        self.terms.push(term, &self.payload);
        self.docs.clear();
        self.positions.clear();
        self.count = 0;
        self.previous = None;
        self.term_count += 1;
        Ok(Some(self.term_count - 1))
    }

    /// Ajoute une clé sans accents et les ordinaux (triés) de ses termes.
    pub(crate) fn push_unaccented(&mut self, key: &[u8], ordinals: &[u32]) {
        self.payload.clear();
        varint::put(&mut self.payload, ordinals.len() as u64);
        put_deltas(&mut self.payload, ordinals);
        self.unaccented.push(key, &self.payload);
    }
}

fn header() -> [u8; HEADER_LEN] {
    let mut header = [0u8; HEADER_LEN];
    header[..8].copy_from_slice(MAGIC);
    header[8..12].copy_from_slice(&VERSION.to_le_bytes());
    header
}

/// Le pied d'un segment, d'après la longueur et le CRC de chaque section.
fn footer(sections: [(usize, u32); SECTION_COUNT]) -> Vec<u8> {
    let mut footer = Vec::with_capacity(FOOTER_LEN);
    let mut offset = HEADER_LEN;
    for (len, crc) in sections {
        footer.extend_from_slice(&(offset as u64).to_le_bytes());
        footer.extend_from_slice(&(len as u64).to_le_bytes());
        footer.extend_from_slice(&crc.to_le_bytes());
        offset += len;
    }
    let footer_crc = crc32(&footer);
    footer.extend_from_slice(&footer_crc.to_le_bytes());
    footer.extend_from_slice(MAGIC_END);
    footer
}

/// Un segment encodé, en morceaux : en-tête, sections, pied (jalon 7).
///
/// Les sections ne sont pas recopiées bout à bout en mémoire : elles sont
/// écrites l'une après l'autre dans le fichier ([`Self::write_to`]). Pour un
/// segment de 100 Mo (une fusion), la copie doublait le pic de mémoire.
pub struct Encoded {
    header: [u8; HEADER_LEN],
    sections: [Vec<u8>; SECTION_COUNT],
    footer: Vec<u8>,
}

impl Encoded {
    fn new(sections: [Vec<u8>; SECTION_COUNT]) -> Encoded {
        let footer = footer(std::array::from_fn(|i| (sections[i].len(), crc32(&sections[i]))));
        Encoded {
            header: header(),
            sections,
            footer,
        }
    }

    /// Taille du fichier.
    pub fn len(&self) -> usize {
        HEADER_LEN + self.sections.iter().map(Vec::len).sum::<usize>() + self.footer.len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// Écrit le segment, morceau par morceau.
    pub fn write_to(&self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        out.write_all(&self.header)?;
        for section in &self.sections {
            out.write_all(section)?;
        }
        out.write_all(&self.footer)
    }

    /// Le segment d'un seul tenant (tests, [`super::save`]).
    pub fn into_bytes(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len());
        self.write_to(&mut out).expect("écriture en mémoire");
        out
    }
}

/// Une suite croissante : la première valeur, puis les écarts.
fn put_deltas(out: &mut Vec<u8>, values: &[u32]) {
    let mut previous = 0;
    for &v in values {
        varint::put(out, u64::from(v - previous));
        previous = v;
    }
}

/// Le dossier commun à tous les documents (jalon 18), écrit comme « racine »
/// d'un segment : l'index a maintenant plusieurs racines, et un segment peut
/// mêler des fichiers de plusieurs d'entre elles. Le préfixe commun garde
/// l'économie des chemins relatifs (un segment écrit par le watcher, souvent
/// d'un seul dossier, n'écrit le début du chemin qu'une fois) sans rien
/// changer au format. Vide (chemins absolus) si les documents n'ont pas de
/// début commun avec une racine de lecteur (`C:\…` et `D:\…`), ou s'il n'y a
/// aucun document.
fn common_base(docs: &[&DocMeta]) -> PathBuf {
    let mut parents = docs.iter().map(|d| d.path.parent().unwrap_or(Path::new("")));
    let Some(mut common) = parents.next() else {
        return PathBuf::new();
    };
    // Un ancêtre obtenu par `parent()` est une tranche du chemin d'origine :
    // `base.join(relatif)` redonne exactement le chemin (séparateurs compris).
    for parent in parents {
        while !parent.starts_with(common) {
            match common.parent() {
                Some(up) => common = up,
                None => return PathBuf::new(),
            }
        }
    }
    // Sans racine (`C:` seul, ou un chemin relatif), `base.join(relatif)` ne
    // redonnerait pas le chemin : on garde alors les chemins absolus.
    if !common.has_root() {
        return PathBuf::new();
    }
    common.to_path_buf()
}

/// Encode la section DOCS. `root` vide (écrivain du jalon 18) : la racine
/// écrite est le dossier commun aux documents (voir [`common_base`]).
pub(crate) fn encode_docs<'d>(docs: impl ExactSizeIterator<Item = &'d DocMeta>, root: &Path) -> Vec<u8> {
    let docs: Vec<&DocMeta> = docs.collect();
    let base;
    let root = if root.as_os_str().is_empty() {
        base = common_base(&docs);
        base.as_path()
    } else {
        root
    };
    let mut out = Vec::new();
    put_path(&mut out, root);
    varint::put(&mut out, docs.len() as u64);
    for doc in docs {
        // Le chemin relatif, seulement s'il redonne exactement le chemin
        // (sinon, absolu : `racine.join(absolu)` le rend tel quel).
        let relative = doc
            .path
            .strip_prefix(root)
            .ok()
            .filter(|rel| root.join(rel).as_os_str() == doc.path.as_os_str());
        put_path(&mut out, relative.unwrap_or(&doc.path));
        out.push(match doc.language {
            Language::French => 0,
            Language::English => 1,
        });
        varint::put(&mut out, u64::from(doc.token_count));
        out.push(match doc.locations.kind() {
            UnitKind::Page => 0,
            UnitKind::Line => 1,
            UnitKind::Paragraph => 2,
            UnitKind::Slide => 3,
        });
        let starts = doc.locations.starts();
        varint::put(&mut out, starts.len() as u64);
        put_deltas(&mut out, starts);
        varint::put(&mut out, doc.stamp.size);
        varint::put(&mut out, doc.stamp.modified_ns);
    }
    out
}

pub(crate) fn put_path(out: &mut Vec<u8>, path: &Path) {
    if let Some(s) = path.to_str() {
        out.push(0);
        varint::put(out, s.len() as u64);
        out.extend_from_slice(s.as_bytes());
        return;
    }
    // Un chemin Windows peut contenir de l'UTF-16 invalide (rare) : on le
    // garde tel quel, en unités de 16 bits, pour pouvoir rouvrir le fichier.
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        out.push(1);
        varint::put(out, wide.len() as u64);
        for unit in wide {
            out.extend_from_slice(&unit.to_le_bytes());
        }
    }
    #[cfg(not(windows))]
    {
        let lossy = path.to_string_lossy();
        out.push(0);
        varint::put(out, lossy.len() as u64);
        out.extend_from_slice(lossy.as_bytes());
    }
}

pub(crate) fn read_path(cursor: &mut Cursor<'_>) -> Result<PathBuf, StoreError> {
    match cursor.u8()? {
        0 => {
            let len = cursor.varint_usize()?;
            let s =
                std::str::from_utf8(cursor.bytes(len)?).map_err(|_| corrupt("chemin : UTF-8 invalide"))?;
            Ok(PathBuf::from(s))
        }
        1 => {
            let count = cursor.varint_usize()?;
            let raw = cursor.bytes(count.checked_mul(2).ok_or_else(|| corrupt("chemin trop long"))?)?;
            let units: Vec<u16> = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_le_bytes(pair))
                .collect();
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStringExt;
                Ok(PathBuf::from(std::ffi::OsString::from_wide(&units)))
            }
            #[cfg(not(windows))]
            {
                Ok(PathBuf::from(String::from_utf16_lossy(&units)))
            }
        }
        _ => Err(corrupt("chemin : codage inconnu")),
    }
}

/// Un segment vérifié : les positions de ses sections dans le fichier.
#[derive(Debug, Clone)]
pub struct Layout {
    sections: [Range<usize>; SECTION_COUNT],
}

impl Layout {
    /// Vérifie signatures, version, pied et CRC de chaque section.
    pub fn parse(bytes: &[u8]) -> Result<Layout, StoreError> {
        if bytes.len() < HEADER_LEN + FOOTER_LEN {
            return Err(corrupt("segment trop court"));
        }
        let (layout, crcs) = Layout::parse_frame(
            &bytes[..HEADER_LEN],
            &bytes[bytes.len() - FOOTER_LEN..],
            bytes.len(),
        )?;
        for (range, crc) in layout.sections.iter().zip(crcs) {
            if crc32(&bytes[range.clone()]) != crc {
                return Err(corrupt("section abîmée (CRC)"));
            }
        }
        Ok(layout)
    }

    /// Vérifie l'en-tête et le pied d'un segment de `len` octets, sans lire
    /// les sections : leurs positions et leurs CRC attendus.
    fn parse_frame(
        header: &[u8],
        footer: &[u8],
        len: usize,
    ) -> Result<(Layout, [u32; SECTION_COUNT]), StoreError> {
        if len < HEADER_LEN + FOOTER_LEN || header.len() != HEADER_LEN || footer.len() != FOOTER_LEN {
            return Err(corrupt("segment trop court"));
        }
        let mut header = Cursor::new(header);
        if header.bytes(8)? != MAGIC {
            return Err(corrupt("signature de segment absente"));
        }
        let version = header.u32_le()?;
        if version != VERSION {
            return Err(StoreError::UnsupportedVersion {
                what: "segment",
                found: version,
                expected: VERSION,
            });
        }
        // Champ réservé à une future version : doit valoir 0 aujourd'hui.
        // (Ainsi, chaque octet du fichier est vérifié par quelque chose.)
        if header.u32_le()? != 0 {
            return Err(corrupt("champ réservé non nul"));
        }
        let footer_start = len - FOOTER_LEN;
        if &footer[FOOTER_LEN - 8..] != MAGIC_END {
            return Err(corrupt("signature de fin absente (fichier tronqué ?)"));
        }
        let table = &footer[..SECTION_COUNT * 20];
        let mut cursor = Cursor::new(&footer[SECTION_COUNT * 20..]);
        if cursor.u32_le()? != crc32(table) {
            return Err(corrupt("pied de segment abîmé (CRC)"));
        }
        let mut cursor = Cursor::new(table);
        let mut sections: [Range<usize>; SECTION_COUNT] = Default::default();
        let mut crcs = [0u32; SECTION_COUNT];
        let mut expected_start = HEADER_LEN;
        for (range, expected_crc) in sections.iter_mut().zip(&mut crcs) {
            let start = usize::try_from(cursor.u64_le()?).map_err(|_| corrupt("position de section"))?;
            let len = usize::try_from(cursor.u64_le()?).map_err(|_| corrupt("longueur de section"))?;
            let crc = cursor.u32_le()?;
            let end = start
                .checked_add(len)
                .ok_or_else(|| corrupt("section hors du fichier"))?;
            if start != expected_start || end > footer_start {
                return Err(corrupt("section hors du fichier"));
            }
            *expected_crc = crc;
            *range = start..end;
            expected_start = end;
        }
        if expected_start != footer_start {
            return Err(corrupt("octets inattendus avant le pied"));
        }
        Ok((Layout { sections }, crcs))
    }

    pub fn postings<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        &bytes[self.sections[POSTINGS].clone()]
    }
    pub fn terms<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        &bytes[self.sections[TERMS].clone()]
    }
    pub fn unaccented<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        &bytes[self.sections[UNACCENTED].clone()]
    }
    pub fn docs<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        &bytes[self.sections[DOCS].clone()]
    }
}

/// Décode la section DOCS : (racine indexée, documents).
pub fn decode_docs(section: &[u8]) -> Result<(PathBuf, Vec<DocMeta>), StoreError> {
    let mut cursor = Cursor::new(section);
    let root = read_path(&mut cursor)?;
    let count = cursor.varint_usize()?;
    // Chaque document occupe au moins 8 octets : borne l'allocation initiale
    // même si le nombre annoncé est absurde.
    let mut docs = Vec::with_capacity(count.min(section.len() / 8));
    for _ in 0..count {
        let path = root.join(read_path(&mut cursor)?);
        let language = match cursor.u8()? {
            0 => Language::French,
            1 => Language::English,
            _ => return Err(corrupt("langue inconnue")),
        };
        let token_count = cursor.varint_u32()?;
        let kind = match cursor.u8()? {
            0 => UnitKind::Page,
            1 => UnitKind::Line,
            2 => UnitKind::Paragraph,
            3 => UnitKind::Slide,
            _ => return Err(corrupt("type d'unité inconnu")),
        };
        let unit_count = cursor.varint_usize()?;
        let mut starts = Vec::with_capacity(unit_count.min(cursor.rest().len()));
        let mut previous: u32 = 0;
        for _ in 0..unit_count {
            previous = previous
                .checked_add(cursor.varint_u32()?)
                .ok_or_else(|| corrupt("début d'unité hors limites"))?;
            starts.push(previous);
        }
        let stamp = FileStamp {
            size: cursor.varint()?,
            modified_ns: cursor.varint()?,
        };
        docs.push(DocMeta {
            path,
            language,
            token_count,
            locations: LocationMap::new(kind, starts),
            stamp,
        });
    }
    if !cursor.is_empty() {
        return Err(corrupt("octets inattendus après les documents"));
    }
    Ok((root, docs))
}

/// La liste de postings d'un terme, telle que stockée : empruntée au segment
/// s'il est en mémoire, lue dans le fichier sinon (jalon 7).
pub struct TermPostings<'a> {
    doc_freq: usize,
    /// `varint longueur des documents · documents · positions`.
    data: Cow<'a, [u8]>,
    /// La partie « documents » dans `data` ; les positions suivent.
    docs: Range<usize>,
}

/// Lit une charge utile du vocabulaire : (nombre de documents, position et
/// longueur des postings dans la section POSTINGS de `section_len` octets).
fn postings_entry(payload: &[u8], section_len: usize) -> Result<(usize, Range<usize>), StoreError> {
    let mut cursor = Cursor::new(payload);
    let doc_freq = cursor.varint_usize()?;
    let start = cursor.varint_usize()?;
    let len = cursor.varint_usize()?;
    let end = start
        .checked_add(len)
        .filter(|&end| end <= section_len)
        .ok_or_else(|| corrupt("postings hors de la section"))?;
    Ok((doc_freq, start..end))
}

impl<'a> TermPostings<'a> {
    /// Lit l'entrée du vocabulaire (charge utile) et localise ses postings
    /// dans la section POSTINGS, en mémoire.
    pub fn locate(payload: &[u8], postings: &'a [u8]) -> Result<Self, StoreError> {
        let (doc_freq, range) = postings_entry(payload, postings.len())?;
        TermPostings::new(doc_freq, Cow::Borrowed(&postings[range]))
    }

    fn new(doc_freq: usize, data: Cow<'a, [u8]>) -> Result<Self, StoreError> {
        let mut cursor = Cursor::new(&data);
        let docs_len = cursor.varint_usize()?;
        let start = data.len() - cursor.rest().len();
        let end = start
            .checked_add(docs_len)
            .filter(|&end| end <= data.len())
            .ok_or_else(|| corrupt("postings tronqués"))?;
        Ok(TermPostings {
            doc_freq,
            data,
            docs: start..end,
        })
    }

    fn positions(&self) -> &[u8] {
        &self.data[self.docs.end..]
    }

    /// Un curseur sur les (doc, tf) de ce terme. `doc_count` sert à refuser un
    /// DocId impossible.
    fn docs(&self, doc_count: u32) -> DocCursor<'_> {
        DocCursor {
            cursor: Cursor::new(&self.data[self.docs.clone()]),
            remaining: self.doc_freq,
            previous: None,
            doc_count,
        }
    }

    pub fn doc_ids(&self, doc_count: u32) -> Result<Vec<DocId>, StoreError> {
        let mut out = Vec::with_capacity(self.doc_freq.min(self.docs.len()));
        let mut docs = self.docs(doc_count);
        while let Some((doc, _)) = docs.next()? {
            out.push(doc);
        }
        Ok(out)
    }

    /// Première position du terme dans chacun des documents `targets` (triés),
    /// en **un seul passage** sur les postings : on avance en parallèle dans
    /// la liste des documents du terme et dans `targets`, et on saute les
    /// positions des documents qui ne nous intéressent pas.
    ///
    /// Le coût est linéaire en la taille des postings du terme, quel que soit
    /// le nombre de résultats. (Chercher chaque résultat séparément en
    /// repartant du début coûtait un passage *par résultat* : 1 s pour 5 000
    /// résultats.)
    pub fn first_positions(&self, doc_count: u32, targets: &[DocId]) -> Result<Vec<Option<u32>>, StoreError> {
        let mut out = vec![None; targets.len()];
        let mut positions = Cursor::new(self.positions());
        let mut docs = self.docs(doc_count);
        let mut t = 0;
        while t < targets.len() {
            let Some((doc, tf)) = docs.next()? else { break };
            while t < targets.len() && targets[t] < doc {
                t += 1;
            }
            let wanted = t < targets.len() && targets[t] == doc;
            if wanted {
                // Seule la première position sert ; les autres sont sautées.
                out[t] = Some(positions.varint_u32()?);
                positions.skip_varints(tf - 1)?;
                t += 1;
            } else {
                positions.skip_varints(tf)?;
            }
        }
        Ok(out)
    }
}

impl TermPostings<'_> {
    /// La fréquence du terme dans chacun des documents `targets` (triés), 0
    /// s'il n'y apparaît pas. Ne lit que la partie « documents » : les
    /// positions, stockées à part, ne sont pas décodées.
    pub fn tfs(&self, doc_count: u32, targets: &[DocId]) -> Result<Vec<u32>, StoreError> {
        let mut out = vec![0; targets.len()];
        let mut docs = self.docs(doc_count);
        let mut t = 0;
        while t < targets.len() {
            let Some((doc, tf)) = docs.next()? else { break };
            while t < targets.len() && targets[t] < doc {
                t += 1;
            }
            if t < targets.len() && targets[t] == doc {
                out[t] = tf;
                t += 1;
            }
        }
        Ok(out)
    }

    /// Toutes les positions du terme dans chacun des documents `targets`
    /// (triés), en un seul passage, comme [`Self::first_positions`].
    pub fn positions_in(&self, doc_count: u32, targets: &[DocId]) -> Result<Vec<Vec<u32>>, StoreError> {
        let mut out = vec![Vec::new(); targets.len()];
        let mut positions = Cursor::new(self.positions());
        let mut docs = self.docs(doc_count);
        let mut t = 0;
        while t < targets.len() {
            let Some((doc, tf)) = docs.next()? else { break };
            while t < targets.len() && targets[t] < doc {
                t += 1;
            }
            let wanted = t < targets.len() && targets[t] == doc;
            if !wanted {
                // Un document qui ne sert pas : ses positions sont sautées sans
                // être décodées (jalon 9).
                positions.skip_varints(tf)?;
                continue;
            }
            let mut previous: u32 = 0;
            for i in 0..tf {
                let delta = positions.varint_u32()?;
                // 1re position, puis écarts strictement positifs.
                let position = if i == 0 {
                    delta
                } else if delta == 0 {
                    return Err(corrupt("positions non triées"));
                } else {
                    previous
                        .checked_add(delta)
                        .ok_or_else(|| corrupt("position hors limites"))?
                };
                out[t].push(position);
                previous = position;
            }
            t += 1;
        }
        Ok(out)
    }
}

/// Décodage séquentiel des (doc, tf) d'une liste de postings, avec
/// vérification : DocId strictement croissants et existants, tf non nul.
struct DocCursor<'a> {
    cursor: Cursor<'a>,
    remaining: usize,
    previous: Option<DocId>,
    doc_count: u32,
}

impl DocCursor<'_> {
    fn next(&mut self) -> Result<Option<(DocId, u32)>, StoreError> {
        if self.remaining == 0 {
            return Ok(None);
        }
        self.remaining -= 1;
        let delta = self.cursor.varint_u32()?;
        let doc = match self.previous {
            None => delta,
            Some(_) if delta == 0 => return Err(corrupt("postings non triés")),
            Some(p) => p
                .checked_add(delta)
                .ok_or_else(|| corrupt("DocId hors limites"))?,
        };
        if doc >= self.doc_count {
            return Err(corrupt("DocId hors limites"));
        }
        let tf = self.cursor.varint_u32()?;
        if tf == 0 {
            return Err(corrupt("posting sans occurrence"));
        }
        self.previous = Some(doc);
        Ok(Some((doc, tf)))
    }
}

impl TermPostings<'_> {
    /// Tous les postings, avec leurs positions, dans l'ordre : `f(doc, positions)`.
    /// Sert à la fusion de segments, qui recopie tout.
    pub fn for_each_posting(
        &self,
        doc_count: u32,
        mut f: impl FnMut(DocId, &[u32]),
    ) -> Result<(), StoreError> {
        let mut positions = Cursor::new(self.positions());
        let mut docs = self.docs(doc_count);
        let mut buffer = Vec::new();
        while let Some((doc, tf)) = docs.next()? {
            buffer.clear();
            let mut previous: u32 = 0;
            for i in 0..tf {
                let delta = positions.varint_u32()?;
                let position = if i == 0 {
                    delta
                } else if delta == 0 {
                    return Err(corrupt("positions non triées"));
                } else {
                    previous
                        .checked_add(delta)
                        .ok_or_else(|| corrupt("position hors limites"))?
                };
                buffer.push(position);
                previous = position;
            }
            f(doc, &buffer);
        }
        Ok(())
    }
}

/// Où sont les octets d'un segment ouvert.
#[derive(Debug)]
enum Storage {
    /// Tout le fichier en mémoire (tests, segments reçus en octets).
    Memory(Vec<u8>),
    /// Le fichier ouvert : les postings y sont lus à la demande (jalon 7).
    File(File),
}

/// Un segment ouvert. Le vocabulaire, les clés sans accents et la table des
/// documents (décodée) sont en mémoire ; les **postings restent sur le
/// disque** et sont lus terme par terme, à la demande.
///
/// Jusqu'au jalon 6, tout le fichier était lu en mémoire : les postings (plus
/// de 90 % du fichier) occupaient la RAM de l'application en permanence, alors
/// qu'une requête n'en lit que quelques-uns. Le système garde en cache les
/// pages lues récemment : une requête répétée ne touche pas le disque.
///
/// Immuable : plusieurs instantanés de l'index peuvent le partager
/// (`Arc<Segment>`). Les lectures sont positionnées (`seek_read`), donc
/// plusieurs threads peuvent chercher en même temps.
#[derive(Debug)]
pub struct Segment {
    storage: Storage,
    len: usize,
    layout: Layout,
    terms: Vec<u8>,
    unaccented: Vec<u8>,
    root: PathBuf,
    docs: Vec<DocMeta>,
    term_count: usize,
    unaccented_count: usize,
}

/// Lit exactement `buf.len()` octets à la position `offset`, sans déplacer
/// de curseur partagé (plusieurs threads lisent le même fichier).
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut done = 0;
        while done < buf.len() {
            match file.seek_read(&mut buf[done..], offset + done as u64)? {
                0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                n => done += n,
            }
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_exact_at(buf, offset)
    }
}

impl Segment {
    /// Vérifie et ouvre un segment déjà en mémoire (signatures, CRC, tables,
    /// documents).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Segment, StoreError> {
        let layout = Layout::parse(&bytes)?;
        let terms = layout.terms(&bytes).to_vec();
        let unaccented = layout.unaccented(&bytes).to_vec();
        let (root, docs) = decode_docs(layout.docs(&bytes))?;
        let len = bytes.len();
        Segment::assemble(Storage::Memory(bytes), len, layout, terms, unaccented, root, docs)
    }

    /// Ouvre un segment sur le disque (jalon 7). Tout est vérifié comme par
    /// [`Self::from_bytes`], CRC des postings compris, mais les postings sont
    /// lus par blocs de 1 Mo, sans être gardés.
    ///
    /// Le fichier est ouvert en partage complet, **suppression comprise** :
    /// l'écrivain peut supprimer un segment remplacé pendant qu'un lecteur
    /// (cette application, ou une recherche en ligne de commande) s'en sert
    /// encore. Le lecteur garde son fichier jusqu'à ce qu'il le lâche.
    pub fn open(path: &Path) -> Result<Segment, StoreError> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1;
            const FILE_SHARE_WRITE: u32 = 2;
            const FILE_SHARE_DELETE: u32 = 4;
            options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
        }
        let file = super::with_retry(|| options.open(path))?;
        let len = usize::try_from(file.metadata()?.len()).map_err(|_| corrupt("segment trop grand"))?;
        if len < HEADER_LEN + FOOTER_LEN {
            return Err(corrupt("segment trop court"));
        }
        let mut header = [0u8; HEADER_LEN];
        read_exact_at(&file, &mut header, 0)?;
        let mut footer = [0u8; FOOTER_LEN];
        read_exact_at(&file, &mut footer, (len - FOOTER_LEN) as u64)?;
        let (layout, crcs) = Layout::parse_frame(&header, &footer, len)?;

        // Les postings : vérifiés au passage, sans être gardés.
        let postings = &layout.sections[POSTINGS];
        let mut crc = Crc32::new();
        let mut chunk = vec![0u8; (1 << 20).min(postings.len())];
        let mut offset = postings.start;
        while offset < postings.end {
            let n = chunk.len().min(postings.end - offset);
            read_exact_at(&file, &mut chunk[..n], offset as u64)?;
            crc.update(&chunk[..n]);
            offset += n;
        }
        if crc.finish() != crcs[POSTINGS] {
            return Err(corrupt("section abîmée (CRC)"));
        }
        let read = |i: usize| -> Result<Vec<u8>, StoreError> {
            let range = &layout.sections[i];
            let mut buf = vec![0u8; range.len()];
            read_exact_at(&file, &mut buf, range.start as u64)?;
            if crc32(&buf) != crcs[i] {
                return Err(corrupt("section abîmée (CRC)"));
            }
            Ok(buf)
        };
        let terms = read(TERMS)?;
        let unaccented = read(UNACCENTED)?;
        let (root, docs) = decode_docs(&read(DOCS)?)?;
        Segment::assemble(Storage::File(file), len, layout, terms, unaccented, root, docs)
    }

    fn assemble(
        storage: Storage,
        len: usize,
        layout: Layout,
        terms: Vec<u8>,
        unaccented: Vec<u8>,
        root: PathBuf,
        docs: Vec<DocMeta>,
    ) -> Result<Segment, StoreError> {
        let term_count = Table::parse(&terms)?.len();
        let unaccented_count = Table::parse(&unaccented)?.len();
        if u32::try_from(docs.len()).is_err() || u32::try_from(term_count).is_err() {
            return Err(corrupt("segment trop grand"));
        }
        Ok(Segment {
            storage,
            len,
            layout,
            terms,
            unaccented,
            root,
            docs,
            term_count,
            unaccented_count,
        })
    }

    /// Le dossier indexé, tel qu'enregistré dans le segment.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn docs(&self) -> &[DocMeta] {
        &self.docs
    }

    pub fn doc_count(&self) -> u32 {
        self.docs.len() as u32
    }

    pub fn term_count(&self) -> usize {
        self.term_count
    }

    pub fn unaccented_count(&self) -> usize {
        self.unaccented_count
    }

    pub fn byte_len(&self) -> usize {
        self.len
    }

    /// Octets du fichier gardés en mémoire par ce segment (la table des
    /// documents décodée en plus) : tout le fichier s'il a été reçu en
    /// mémoire, sinon le vocabulaire et les clés sans accents.
    pub fn resident_bytes(&self) -> usize {
        let tables = self.terms.len() + self.unaccented.len();
        match &self.storage {
            Storage::Memory(bytes) => bytes.len() + tables,
            Storage::File(_) => tables,
        }
    }

    pub fn terms(&self) -> Result<Table<'_>, StoreError> {
        Table::parse(&self.terms)
    }

    pub fn unaccented(&self) -> Result<Table<'_>, StoreError> {
        Table::parse(&self.unaccented)
    }

    /// Les postings d'un terme, d'après sa charge utile dans le vocabulaire :
    /// empruntés à la mémoire, ou lus dans le fichier (une seule lecture).
    pub fn postings_of(&self, payload: &[u8]) -> Result<TermPostings<'_>, StoreError> {
        let section = &self.layout.sections[POSTINGS];
        match &self.storage {
            Storage::Memory(bytes) => TermPostings::locate(payload, &bytes[section.clone()]),
            Storage::File(file) => {
                let (doc_freq, range) = postings_entry(payload, section.len())?;
                let mut data = vec![0u8; range.len()];
                read_exact_at(file, &mut data, (section.start + range.start) as u64)?;
                TermPostings::new(doc_freq, Cow::Owned(data))
            }
        }
    }

    /// Les postings du terme d'ordinal `ordinal`.
    pub fn term_postings(&self, ordinal: u32) -> Result<TermPostings<'_>, StoreError> {
        let (_, payload) = self.terms()?.nth(ordinal)?;
        self.postings_of(payload)
    }
}

/// Décode la liste d'ordinaux d'une clé sans accents.
pub fn decode_ordinals(payload: &[u8], term_count: usize) -> Result<Vec<TermId>, StoreError> {
    let mut cursor = Cursor::new(payload);
    let n = cursor.varint_usize()?;
    let mut out = Vec::with_capacity(n.min(payload.len()));
    let mut previous: u32 = 0;
    for _ in 0..n {
        previous = previous
            .checked_add(cursor.varint_u32()?)
            .ok_or_else(|| corrupt("ordinal hors limites"))?;
        if previous as usize >= term_count {
            return Err(corrupt("ordinal hors limites"));
        }
        out.push(previous);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::text::from_string;

    /// Jalon 18 : la racine écrite est le dossier commun aux documents, ou
    /// rien s'ils sont sur deux lecteurs ; les chemins relus sont les mêmes.
    #[test]
    fn dossier_commun_des_documents() {
        let doc = |path: &str| DocMeta {
            path: PathBuf::from(path),
            language: Language::French,
            token_count: 1,
            locations: LocationMap::new(UnitKind::Line, vec![0]),
            stamp: FileStamp::default(),
        };
        let same = [doc(r"C:\Cours\Maths\a.txt"), doc(r"C:\Cours\Physique\b.txt")];
        let disjoint = [doc(r"C:\Cours\a.txt"), doc(r"D:\Projets\b.txt")];
        for (docs, base) in [(&same[..], r"C:\Cours"), (&disjoint[..], "")] {
            let refs: Vec<&DocMeta> = docs.iter().collect();
            if cfg!(windows) {
                assert_eq!(common_base(&refs), PathBuf::from(base));
            }
            let (root, decoded) = decode_docs(&encode_docs(docs.iter(), Path::new(""))).unwrap();
            assert_eq!(root, common_base(&refs));
            assert_eq!(decoded, docs);
        }
        assert_eq!(common_base(&[]), PathBuf::new());
    }

    /// Un segment écrit au fil de l'eau dans un fichier (jalon 8) est
    /// identique, octet pour octet, au segment encodé en mémoire.
    #[test]
    fn ecrit_au_fil_de_l_eau_identique_a_la_memoire() {
        let mut index = InMemoryIndex::new();
        let texts = [
            "Le théorème de Pythagore, encore le théorème.",
            "Transformée de Fourier et données diagonalisées.",
            "",
            "binary search tree, search again",
        ];
        for (i, text) in texts.iter().enumerate() {
            index.add_document(
                PathBuf::from(format!("racine/doc{i}.txt")),
                FileStamp::default(),
                &from_string(text.to_string()),
            );
        }
        let root = Path::new("racine");
        let in_memory = encode(&index, root);

        let path = std::env::temp_dir().join(format!("indexfiles-segment-{}.ixf", std::process::id()));
        let mut writer = SegmentWriter::create(&path).unwrap();
        let docs = encode_into(&index, root, &mut writer).unwrap();
        writer.finish(docs).unwrap();
        let on_disk = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(on_disk, in_memory);
        assert!(Segment::from_bytes(on_disk).is_ok());
    }
}
