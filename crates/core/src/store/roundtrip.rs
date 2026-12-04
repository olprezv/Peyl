//! Jalon 23 : allers-retours sur des données **tirées au hasard**.
//!
//! Les autres tests de ce module écrivent quelques valeurs choisies à la main.
//! Ceux-ci tirent des milliers de listes (entiers de toutes tailles, postings,
//! positions, vocabulaire) avec un générateur à graine fixe, les écrivent avec
//! le vrai code d'écriture d'un segment, puis vérifient que la lecture redonne
//! exactement ce qui a été écrit, par tous les chemins de lecture
//! (décodage complet, saut des positions, documents choisis).
//!
//! Graine fixe : un échec se reproduit à l'identique. Pour explorer d'autres
//! tirages, `INDEXFILES_GRAINE=<n> cargo test -p indexfiles-core roundtrip`.
//! Aucune dépendance : le générateur est [`Rng`] (splitmix64).

use super::segment::{self, Segment, SegmentWriter, decode_ordinals};
use super::strtable::{self, Table};
use super::varint::{self, Cursor};
use crate::analysis::Language;
use crate::index::{DocId, DocMeta, FileStamp};
use crate::location::{LocationMap, UnitKind};

/// Générateur pseudo-aléatoire splitmix64 (Steele, Lea et Flood, 2014) :
/// quelques lignes, de bonne qualité pour des tests, et reproductible.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    /// La graine des tests : `INDEXFILES_GRAINE` si elle est donnée.
    pub(crate) fn from_env(default: u64) -> Rng {
        let seed = std::env::var("INDEXFILES_GRAINE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(default);
        Rng(seed)
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Un entier dans `0..n` (`n` > 0).
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// Vrai une fois sur `n`.
    pub(crate) fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    /// Un entier de taille variée : uniforme sur 0 à 64 bits utiles, pour que
    /// les varints de 1 à 10 octets soient tous fréquents.
    fn wide(&mut self) -> u64 {
        let bits = self.below(65) as u32;
        if bits == 0 {
            0
        } else {
            self.next_u64() >> (64 - bits)
        }
    }
}

/// Les valeurs limites d'un varint : changements de longueur, 2^63, u64::MAX.
fn edge_values() -> Vec<u64> {
    let mut out = vec![0, 1, u64::MAX, u64::MAX - 1, 1 << 63];
    for k in 1..=9 {
        let limit = 1u64 << (7 * k);
        out.extend([limit - 1, limit, limit + 1]);
    }
    out.extend([u64::from(u32::MAX), u64::from(u32::MAX) + 1]);
    out
}

#[test]
fn varints_aller_retour() {
    let mut rng = Rng::from_env(0x1D3F_0001);
    let mut values = edge_values();
    for _ in 0..200_000 {
        values.push(rng.wide());
    }
    let mut bytes = Vec::new();
    for &v in &values {
        varint::put(&mut bytes, v);
    }
    let mut cursor = Cursor::new(&bytes);
    for &v in &values {
        assert_eq!(cursor.varint().unwrap(), v);
    }
    assert!(cursor.is_empty(), "octets en trop après la lecture");

    // Longueur : 1 octet par tranche de 7 bits.
    for &v in &edge_values() {
        let mut one = Vec::new();
        varint::put(&mut one, v);
        let bits = 64 - v.leading_zeros() as usize;
        assert_eq!(one.len(), bits.div_ceil(7).max(1), "longueur de {v}");
    }
}

/// `skip_varints(n)` arrive exactement où `n` lectures arriveraient, quels
/// que soient `n` et l'alignement (il compte 8 octets à la fois).
#[test]
fn sauter_des_varints_egale_les_lire() {
    let mut rng = Rng::from_env(0x1D3F_0002);
    for _ in 0..2_000 {
        let count = rng.below(300) as usize;
        let mut bytes = Vec::new();
        for _ in 0..count {
            // Surtout de petites valeurs, comme des écarts de positions.
            let v = if rng.one_in(4) { rng.wide() } else { rng.below(300) };
            varint::put(&mut bytes, v);
        }
        let mut done = 0;
        let mut skipping = Cursor::new(&bytes);
        let mut reading = Cursor::new(&bytes);
        while done < count {
            let n = rng.below((count - done) as u64 + 1) as u32;
            skipping.skip_varints(n).unwrap();
            for _ in 0..n {
                reading.varint().unwrap();
            }
            assert_eq!(skipping.pos(), reading.pos());
            done += n as usize;
        }
        // Un de plus que ce qu'il y a : une erreur, pas une panique.
        assert!(skipping.skip_varints(1).is_err());
    }
}

/// Des octets quelconques : chaque lecture donne une valeur ou une erreur,
/// jamais une panique, et n'avance jamais au-delà du tampon.
#[test]
fn varints_sur_octets_quelconques() {
    let mut rng = Rng::from_env(0x1D3F_0003);
    for _ in 0..5_000 {
        let len = rng.below(40) as usize;
        let bytes: Vec<u8> = (0..len)
            .map(|_| {
                // Beaucoup d'octets « à suivre » (bit 7), pour les varints trop longs.
                if rng.one_in(2) {
                    0x80 | rng.below(128) as u8
                } else {
                    rng.below(256) as u8
                }
            })
            .collect();
        let mut cursor = Cursor::new(&bytes);
        while cursor.varint().is_ok() {}
        assert!(cursor.pos() <= bytes.len());
        let mut skipping = Cursor::new(&bytes);
        let _ = skipping.skip_varints(rng.below(50) as u32);
        assert!(skipping.pos() <= bytes.len());
        let _ = Cursor::new(&bytes).varint_u32();
    }
}

/// Une suite strictement croissante de `n` valeurs sous `max`, très serrée
/// ou très espacée selon le tirage.
fn increasing(rng: &mut Rng, n: usize, max: u64) -> Vec<u32> {
    let spread = match rng.below(3) {
        0 => 3,
        1 => 1_000,
        _ => max / (n as u64 + 1),
    }
    .max(1);
    let mut out = Vec::with_capacity(n);
    let mut v = rng.below(spread);
    for _ in 0..n {
        if v >= max {
            break;
        }
        out.push(v as u32);
        v += 1 + rng.below(spread);
    }
    out
}

fn doc_meta(i: u32) -> DocMeta {
    DocMeta {
        path: std::env::temp_dir().join(format!("roundtrip-{i}.txt")),
        language: Language::French,
        token_count: i,
        locations: LocationMap::new(UnitKind::Line, vec![0]),
        stamp: FileStamp::default(),
    }
}

/// Un terme au hasard : préfixes partagés (le vocabulaire est compressé par
/// préfixe), accents et caractères hors du plan de base.
fn term(rng: &mut Rng) -> String {
    const PIECES: &[&str] = &["a", "b", "é", "ab", "abc", "z", "ç", "€", "😀", "x", "mot", "ü"];
    (0..1 + rng.below(6))
        .map(|_| PIECES[rng.below(PIECES.len() as u64) as usize])
        .collect()
}

/// Ce qu'on écrit pour un terme : ses documents et leurs positions.
type Postings = Vec<(DocId, Vec<u32>)>;

/// Écrit un segment complet de termes et de postings tirés au hasard avec le
/// vrai écrivain, le relit, et compare par tous les chemins de lecture.
#[test]
fn segments_aller_retour() {
    let mut rng = Rng::from_env(0x1D3F_0004);
    for round in 0..60 {
        let doc_count = 1 + rng.below(if round % 3 == 0 { 20 } else { 3_000 }) as u32;
        let mut terms: Vec<String> = (0..rng.below(120)).map(|_| term(&mut rng)).collect();
        terms.sort();
        terms.dedup();
        let mut expected: Vec<(String, Postings)> = Vec::new();
        let mut writer = SegmentWriter::in_memory();
        for t in &terms {
            let df = 1 + rng.below(u64::from(doc_count).min(200)) as usize;
            let docs = increasing(&mut rng, df, u64::from(doc_count));
            if docs.is_empty() {
                // Un terme sans posting n'est pas écrit.
                assert_eq!(writer.finish_term(t.as_bytes()).unwrap(), None);
                continue;
            }
            let postings: Postings = docs
                .into_iter()
                .map(|doc| {
                    let most = if rng.one_in(10) { 500 } else { 6 };
                    let tf = 1 + rng.below(most) as usize;
                    // Jusqu'aux grandes positions, près de u32::MAX.
                    let max = if rng.one_in(20) {
                        u64::from(u32::MAX)
                    } else {
                        100_000
                    };
                    let positions = increasing(&mut rng, tf, max);
                    (doc, if positions.is_empty() { vec![0] } else { positions })
                })
                .collect();
            for (doc, positions) in &postings {
                writer.add_posting(*doc, positions);
            }
            writer.finish_term(t.as_bytes()).unwrap();
            expected.push((t.clone(), postings));
        }
        // Les clés sans accents : des listes d'ordinaux croissantes.
        let mut keys: Vec<String> = (0..rng.below(40)).map(|_| term(&mut rng)).collect();
        keys.sort();
        keys.dedup();
        let key_lists: Vec<Vec<u32>> = keys
            .iter()
            .map(|_| {
                let n = 1 + rng.below(5) as usize;
                increasing(&mut rng, n, expected.len().max(1) as u64)
            })
            .collect();
        if !expected.is_empty() {
            for (key, ordinals) in keys.iter().zip(&key_lists) {
                writer.push_unaccented(key.as_bytes(), ordinals);
            }
        }

        let docs: Vec<DocMeta> = (0..doc_count).map(doc_meta).collect();
        let bytes = writer
            .finish(segment::encode_docs(docs.iter(), std::path::Path::new("")))
            .into_bytes();
        let segment = Segment::from_bytes(bytes).unwrap();
        assert_eq!(segment.doc_count(), doc_count);
        assert_eq!(segment.docs(), &docs[..]);
        assert_eq!(segment.term_count(), expected.len());

        let table = segment.terms().unwrap();
        for (ordinal, (t, postings)) in expected.iter().enumerate() {
            let ordinal = ordinal as u32;
            assert_eq!(table.get(t.as_bytes()).unwrap().map(|(o, _)| o), Some(ordinal));
            assert_eq!(table.nth(ordinal).unwrap().0, t.as_bytes());
            let read = segment.term_postings(ordinal).unwrap();

            let mut all: Postings = Vec::new();
            read.for_each_posting(doc_count, |doc, positions| all.push((doc, positions.to_vec())))
                .unwrap();
            assert_eq!(&all, postings, "terme {t:?}");
            let ids: Vec<DocId> = postings.iter().map(|p| p.0).collect();
            assert_eq!(read.doc_ids(doc_count).unwrap(), ids);

            // Des documents choisis, présents ou non : positions sautées.
            let mut targets: Vec<DocId> = (0..rng.below(30))
                .map(|_| {
                    if !ids.is_empty() && rng.one_in(2) {
                        ids[rng.below(ids.len() as u64) as usize]
                    } else {
                        rng.below(u64::from(doc_count)) as DocId
                    }
                })
                .collect();
            targets.sort_unstable();
            targets.dedup();
            let find = |doc: DocId| postings.iter().find(|p| p.0 == doc).map(|p| &p.1);
            let tfs: Vec<u32> = targets
                .iter()
                .map(|&d| find(d).map_or(0, |p| p.len() as u32))
                .collect();
            let firsts: Vec<Option<u32>> = targets.iter().map(|&d| find(d).map(|p| p[0])).collect();
            let all_pos: Vec<Vec<u32>> = targets
                .iter()
                .map(|&d| find(d).cloned().unwrap_or_default())
                .collect();
            assert_eq!(read.tfs(doc_count, &targets).unwrap(), tfs);
            assert_eq!(read.first_positions(doc_count, &targets).unwrap(), firsts);
            assert_eq!(read.positions_in(doc_count, &targets).unwrap(), all_pos);
        }

        let unaccented = segment.unaccented().unwrap();
        let mut seen = 0;
        unaccented
            .for_each(|_, key, payload| {
                let i = keys
                    .iter()
                    .position(|k| k.as_bytes() == key)
                    .expect("clé inconnue");
                assert_eq!(decode_ordinals(payload, expected.len()).unwrap(), key_lists[i]);
                seen += 1;
            })
            .unwrap();
        assert_eq!(seen, if expected.is_empty() { 0 } else { keys.len() });
    }
}

/// La table de chaînes seule (vocabulaire compressé par préfixe) : clés
/// longues, très proches, charges utiles de toutes tailles.
#[test]
fn table_de_chaines_aller_retour() {
    let mut rng = Rng::from_env(0x1D3F_0005);
    for _ in 0..300 {
        let mut keys: Vec<Vec<u8>> = (0..rng.below(400))
            .map(|_| {
                let mut k = term(&mut rng).into_bytes();
                if rng.one_in(5) {
                    k.extend(std::iter::repeat_n(b'q', rng.below(300) as usize));
                }
                k
            })
            .collect();
        keys.sort();
        keys.dedup();
        let payloads: Vec<Vec<u8>> = keys
            .iter()
            .map(|_| (0..rng.below(20)).map(|_| rng.below(256) as u8).collect())
            .collect();
        let mut writer = strtable::Writer::new();
        for (k, p) in keys.iter().zip(&payloads) {
            writer.push(k, p);
        }
        let bytes = writer.finish();
        let table = Table::parse(&bytes).unwrap();
        assert_eq!(table.len(), keys.len());
        for (i, (k, p)) in keys.iter().zip(&payloads).enumerate() {
            assert_eq!(table.get(k).unwrap(), Some((i as u32, &p[..])));
            let (key, payload) = table.nth(i as u32).unwrap();
            assert_eq!((&key[..], payload), (&k[..], &p[..]));
        }
        // Une clé absente, entre deux autres.
        let mut absent = term(&mut rng).into_bytes();
        absent.push(0);
        if keys.binary_search(&absent).is_err() {
            assert_eq!(table.get(&absent).unwrap(), None);
        }
    }
}

/// Un segment valide dont on change un octet, qu'on tronque ou qu'on
/// allonge : refusé à l'ouverture (CRC, signatures), jamais de panique.
#[test]
fn segment_abime_refuse_sans_panique() {
    let mut rng = Rng::from_env(0x1D3F_0006);
    let mut writer = SegmentWriter::in_memory();
    for (i, t) in ["alpha", "beta", "gamma", "élan"].iter().enumerate() {
        writer.add_posting(i as DocId, &[1, 5, 9]);
        writer.add_posting(i as DocId + 1, &[2]);
        writer.finish_term(t.as_bytes()).unwrap();
    }
    let docs: Vec<DocMeta> = (0..6).map(doc_meta).collect();
    let good = writer
        .finish(segment::encode_docs(docs.iter(), std::path::Path::new("")))
        .into_bytes();
    assert!(Segment::from_bytes(good.clone()).is_ok());
    for _ in 0..3_000 {
        let mut bad = good.clone();
        match rng.below(4) {
            0 => {
                let at = rng.below(bad.len() as u64) as usize;
                bad[at] ^= 1 << rng.below(8);
            }
            1 => bad.truncate(rng.below(bad.len() as u64) as usize),
            2 => bad.extend((0..1 + rng.below(16)).map(|_| rng.below(256) as u8)),
            _ => {
                for _ in 0..1 + rng.below(8) {
                    let at = rng.below(bad.len() as u64) as usize;
                    bad[at] = rng.below(256) as u8;
                }
            }
        }
        if bad != good {
            assert!(Segment::from_bytes(bad).is_err(), "segment abîmé accepté");
        }
    }
}

#[test]
fn graine_reproductible() {
    let (mut a, mut b) = (Rng::new(42), Rng::new(42));
    for _ in 0..100 {
        assert_eq!(a.next_u64(), b.next_u64());
    }
    // Valeur de référence de splitmix64 (graine 0).
    assert_eq!(Rng::new(0).next_u64(), 0xE220_A839_7B1D_CDAF);
}
