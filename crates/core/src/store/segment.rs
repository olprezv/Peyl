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

use std::ops::Range;
use std::path::{Path, PathBuf};

use super::crc32::crc32;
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
    // Sur disque, l'identifiant d'un terme est son rang dans le vocabulaire
    // trié. `ordinal_of[id mémoire] = rang`.
    let mut by_term: Vec<TermId> = (0..index.term_count() as TermId).collect();
    by_term.sort_unstable_by(|&a, &b| index.term(a).cmp(index.term(b)));
    let mut ordinal_of = vec![0u32; by_term.len()];
    for (ordinal, &id) in by_term.iter().enumerate() {
        ordinal_of[id as usize] = ordinal as u32;
    }

    let mut writer = SegmentWriter::default();
    for &id in &by_term {
        let list = index.postings_by_id(id);
        writer.push_term(
            index.term(id).as_bytes(),
            list.iter().map(|p| (p.doc, p.positions.as_slice())),
        );
    }

    let mut keys: Vec<(&str, &[TermId])> = index.unaccented_entries().collect();
    keys.sort_unstable_by_key(|&(key, _)| key);
    for (key, ids) in keys {
        let mut ordinals: Vec<u32> = ids.iter().map(|&id| ordinal_of[id as usize]).collect();
        ordinals.sort_unstable();
        writer.push_unaccented(key.as_bytes(), &ordinals);
    }

    writer.finish(encode_docs(index.docs().iter(), root))
}

/// Écriture d'un segment, terme par terme, dans l'ordre alphabétique. Sert à
/// l'index en mémoire ([`encode`]) comme à la fusion de segments (jalon 5),
/// qui ne passe pas par un index en mémoire.
#[derive(Default)]
pub(crate) struct SegmentWriter {
    postings: Vec<u8>,
    terms: strtable::Writer,
    unaccented: strtable::Writer,
    payload: Vec<u8>,
    term_count: u32,
}

impl SegmentWriter {
    /// Ajoute un terme et ses postings `(doc, positions)`, triés par document.
    /// Renvoie l'ordinal du terme. Les termes doivent arriver triés.
    pub(crate) fn push_term<'p>(
        &mut self,
        term: &[u8],
        postings: impl Iterator<Item = (DocId, &'p [u32])>,
    ) -> u32 {
        let start = self.postings.len();
        let count = encode_postings(postings, &mut self.postings);
        self.payload.clear();
        varint::put(&mut self.payload, count as u64);
        varint::put(&mut self.payload, start as u64);
        varint::put(&mut self.payload, (self.postings.len() - start) as u64);
        self.terms.push(term, &self.payload);
        self.term_count += 1;
        self.term_count - 1
    }

    /// Ajoute une clé sans accents et les ordinaux (triés) de ses termes.
    pub(crate) fn push_unaccented(&mut self, key: &[u8], ordinals: &[u32]) {
        self.payload.clear();
        varint::put(&mut self.payload, ordinals.len() as u64);
        put_deltas(&mut self.payload, ordinals);
        self.unaccented.push(key, &self.payload);
    }

    /// Termine le segment, avec sa section DOCS déjà encodée.
    pub(crate) fn finish(self, docs: Vec<u8>) -> Vec<u8> {
        assemble([self.postings, self.terms.finish(), self.unaccented.finish(), docs])
    }
}

/// En-tête, sections, pied.
fn assemble(sections: [Vec<u8>; SECTION_COUNT]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + sections.iter().map(Vec::len).sum::<usize>() + FOOTER_LEN);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let mut footer = Vec::with_capacity(FOOTER_LEN);
    for section in &sections {
        footer.extend_from_slice(&(out.len() as u64).to_le_bytes());
        footer.extend_from_slice(&(section.len() as u64).to_le_bytes());
        footer.extend_from_slice(&crc32(section).to_le_bytes());
        out.extend_from_slice(section);
    }
    let footer_crc = crc32(&footer);
    out.extend_from_slice(&footer);
    out.extend_from_slice(&footer_crc.to_le_bytes());
    out.extend_from_slice(MAGIC_END);
    out
}

/// Encode une liste de postings ; renvoie leur nombre.
fn encode_postings<'p>(list: impl Iterator<Item = (DocId, &'p [u32])>, out: &mut Vec<u8>) -> usize {
    let mut docs = Vec::new();
    let mut positions = Vec::new();
    let mut previous: Option<DocId> = None;
    let mut count = 0;
    for (doc, list) in list {
        varint::put(&mut docs, u64::from(doc - previous.unwrap_or(0)));
        varint::put(&mut docs, list.len() as u64);
        previous = Some(doc);
        put_deltas(&mut positions, list);
        count += 1;
    }
    varint::put(out, docs.len() as u64);
    out.extend_from_slice(&docs);
    out.extend_from_slice(&positions);
    count
}

/// Une suite croissante : la première valeur, puis les écarts.
fn put_deltas(out: &mut Vec<u8>, values: &[u32]) {
    let mut previous = 0;
    for &v in values {
        varint::put(out, u64::from(v - previous));
        previous = v;
    }
}

/// Encode la section DOCS.
pub(crate) fn encode_docs<'d>(docs: impl ExactSizeIterator<Item = &'d DocMeta>, root: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    put_path(&mut out, root);
    varint::put(&mut out, docs.len() as u64);
    for doc in docs {
        put_path(&mut out, doc.path.strip_prefix(root).unwrap_or(&doc.path));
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
        let mut header = Cursor::new(&bytes[..HEADER_LEN]);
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
        let footer_start = bytes.len() - FOOTER_LEN;
        let footer = &bytes[footer_start..];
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
        let mut expected_start = HEADER_LEN;
        for range in sections.iter_mut() {
            let start = usize::try_from(cursor.u64_le()?).map_err(|_| corrupt("position de section"))?;
            let len = usize::try_from(cursor.u64_le()?).map_err(|_| corrupt("longueur de section"))?;
            let crc = cursor.u32_le()?;
            let end = start
                .checked_add(len)
                .ok_or_else(|| corrupt("section hors du fichier"))?;
            if start != expected_start || end > footer_start {
                return Err(corrupt("section hors du fichier"));
            }
            if crc32(&bytes[start..end]) != crc {
                return Err(corrupt("section abîmée (CRC)"));
            }
            *range = start..end;
            expected_start = end;
        }
        if expected_start != footer_start {
            return Err(corrupt("octets inattendus avant le pied"));
        }
        Ok(Layout { sections })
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

/// La liste de postings d'un terme, telle que stockée.
pub struct TermPostings<'a> {
    doc_freq: usize,
    docs: &'a [u8],
    positions: &'a [u8],
}

impl<'a> TermPostings<'a> {
    /// Lit l'entrée du vocabulaire (charge utile) et localise ses postings.
    pub fn locate(payload: &[u8], postings: &'a [u8]) -> Result<Self, StoreError> {
        let mut cursor = Cursor::new(payload);
        let doc_freq = cursor.varint_usize()?;
        let start = cursor.varint_usize()?;
        let len = cursor.varint_usize()?;
        let end = start
            .checked_add(len)
            .filter(|&end| end <= postings.len())
            .ok_or_else(|| corrupt("postings hors de la section"))?;
        let mut cursor = Cursor::new(&postings[start..end]);
        let docs_len = cursor.varint_usize()?;
        let docs = cursor.bytes(docs_len)?;
        Ok(TermPostings {
            doc_freq,
            docs,
            positions: cursor.rest(),
        })
    }

    /// Un curseur sur les (doc, tf) de ce terme. `doc_count` sert à refuser un
    /// DocId impossible.
    fn docs(&self, doc_count: u32) -> DocCursor<'a> {
        DocCursor {
            cursor: Cursor::new(self.docs),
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
        let mut positions = Cursor::new(self.positions);
        let mut docs = self.docs(doc_count);
        let mut t = 0;
        while t < targets.len() {
            let Some((doc, tf)) = docs.next()? else { break };
            while t < targets.len() && targets[t] < doc {
                t += 1;
            }
            let wanted = t < targets.len() && targets[t] == doc;
            for i in 0..tf {
                let position = positions.varint_u32()?;
                if wanted && i == 0 {
                    out[t] = Some(position);
                }
            }
            if wanted {
                t += 1;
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
        let mut positions = Cursor::new(self.positions);
        let mut docs = self.docs(doc_count);
        let mut t = 0;
        while t < targets.len() {
            let Some((doc, tf)) = docs.next()? else { break };
            while t < targets.len() && targets[t] < doc {
                t += 1;
            }
            let wanted = t < targets.len() && targets[t] == doc;
            let mut previous: u32 = 0;
            for i in 0..tf {
                let delta = positions.varint_u32()?;
                if wanted {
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
            }
            if wanted {
                t += 1;
            }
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
        let mut positions = Cursor::new(self.positions);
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

/// Un segment ouvert : ses octets, lus en entier, et sa table des documents,
/// décodée à l'ouverture. Le reste (postings, vocabulaire) est décodé à la
/// demande. Immuable : plusieurs instantanés de l'index peuvent le partager
/// (`Arc<Segment>`).
#[derive(Debug)]
pub struct Segment {
    bytes: Vec<u8>,
    layout: Layout,
    root: PathBuf,
    docs: Vec<DocMeta>,
    term_count: usize,
    unaccented_count: usize,
}

impl Segment {
    /// Vérifie et ouvre un segment (signatures, CRC, tables, documents).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Segment, StoreError> {
        let layout = Layout::parse(&bytes)?;
        let term_count = Table::parse(layout.terms(&bytes))?.len();
        let unaccented_count = Table::parse(layout.unaccented(&bytes))?.len();
        let (root, docs) = decode_docs(layout.docs(&bytes))?;
        if u32::try_from(docs.len()).is_err() || u32::try_from(term_count).is_err() {
            return Err(corrupt("segment trop grand"));
        }
        Ok(Segment {
            bytes,
            layout,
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
        self.bytes.len()
    }

    pub fn terms(&self) -> Result<Table<'_>, StoreError> {
        Table::parse(self.layout.terms(&self.bytes))
    }

    pub fn unaccented(&self) -> Result<Table<'_>, StoreError> {
        Table::parse(self.layout.unaccented(&self.bytes))
    }

    /// Les postings d'un terme, d'après sa charge utile dans le vocabulaire.
    pub fn postings_of(&self, payload: &[u8]) -> Result<TermPostings<'_>, StoreError> {
        TermPostings::locate(payload, self.layout.postings(&self.bytes))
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
