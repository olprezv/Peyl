//! Table de chaînes triées, compressée par préfixes, avec accès dichotomique.
//!
//! Sert au vocabulaire (terme → infos de postings) et à la table des clés sans
//! accents. Chaque entrée associe une clé (octets UTF-8) à une charge utile
//! (octets opaques).
//!
//! # Compression par préfixes (« front coding »)
//!
//! Des termes triés partagent souvent leur début. On ne stocke, pour chaque
//! clé, que la longueur du préfixe commun avec la précédente et la fin :
//!
//! ```text
//!   calcul       → partagé 0, suffixe "calcul"
//!   calculatric  → partagé 6, suffixe "atric"
//!   calibr       → partagé 3, suffixe "ibr"
//! ```
//!
//! # Blocs et dichotomie
//!
//! Les entrées sont groupées par blocs de [`BLOCK`]. La première clé d'un bloc
//! est stockée en entier (partagé = 0), et la position de chaque bloc est
//! notée dans un tableau à taille fixe. Pour chercher une clé, on fait une
//! dichotomie sur les premières clés des blocs, puis on lit au plus
//! [`BLOCK`] entrées. Coût : O(log n) blocs + 16 entrées.
//!
//! # Disposition
//!
//! ```text
//! [entrées : varint partagé, varint long. suffixe, suffixe, varint long. charge, charge]…
//! [position de chaque bloc : u64 LE]…
//! [nombre d'entrées : u64 LE] [nombre de blocs : u64 LE]
//! ```
//!
//! Le numéro d'une entrée dans l'ordre trié (son *ordinal*) sert d'identifiant
//! de terme sur disque.

use super::varint::{self, Cursor};
use super::{StoreError, corrupt};

/// Nombre d'entrées par bloc.
pub const BLOCK: usize = 16;

/// Construit une table. Les clés doivent arriver triées, sans doublon.
#[derive(Debug, Default)]
pub struct Writer {
    entries: Vec<u8>,
    block_offsets: Vec<u64>,
    count: usize,
    previous: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, key: &[u8], payload: &[u8]) {
        assert!(
            self.count == 0 || key > self.previous.as_slice(),
            "clés non triées ou en double"
        );
        let shared = if self.count.is_multiple_of(BLOCK) {
            self.block_offsets.push(self.entries.len() as u64);
            0
        } else {
            common_prefix(&self.previous, key)
        };
        varint::put(&mut self.entries, shared as u64);
        varint::put(&mut self.entries, (key.len() - shared) as u64);
        self.entries.extend_from_slice(&key[shared..]);
        varint::put(&mut self.entries, payload.len() as u64);
        self.entries.extend_from_slice(payload);
        self.previous.clear();
        self.previous.extend_from_slice(key);
        self.count += 1;
    }

    pub fn finish(self) -> Vec<u8> {
        let mut out = self.entries;
        for offset in &self.block_offsets {
            out.extend_from_slice(&offset.to_le_bytes());
        }
        out.extend_from_slice(&(self.count as u64).to_le_bytes());
        out.extend_from_slice(&(self.block_offsets.len() as u64).to_le_bytes());
        out
    }
}

fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// Lecture d'une table, sans copie : tout pointe dans le tampon d'origine.
#[derive(Debug, Clone, Copy)]
pub struct Table<'a> {
    entries: &'a [u8],
    offsets: &'a [u8],
    count: usize,
    blocks: usize,
}

impl<'a> Table<'a> {
    /// Vérifie la structure (tailles cohérentes) en O(1).
    pub fn parse(section: &'a [u8]) -> Result<Self, StoreError> {
        let n = section.len();
        if n < 16 {
            return Err(corrupt("table trop courte"));
        }
        let mut tail = Cursor::new(&section[n - 16..]);
        let count = usize::try_from(tail.u64_le()?).map_err(|_| corrupt("table : nombre d'entrées"))?;
        let blocks = usize::try_from(tail.u64_le()?).map_err(|_| corrupt("table : nombre de blocs"))?;
        if blocks != count.div_ceil(BLOCK) {
            return Err(corrupt("table : nombre de blocs incohérent"));
        }
        let offsets_len = blocks
            .checked_mul(8)
            .filter(|&len| len <= n - 16)
            .ok_or_else(|| corrupt("table : index des blocs trop grand"))?;
        let entries_end = n - 16 - offsets_len;
        Ok(Table {
            entries: &section[..entries_end],
            offsets: &section[entries_end..n - 16],
            count,
            blocks,
        })
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn block_start(&self, block: usize) -> Result<usize, StoreError> {
        let raw = &self.offsets[block * 8..block * 8 + 8];
        let offset = usize::try_from(u64::from_le_bytes(raw.try_into().unwrap()))
            .ok()
            .filter(|&o| o <= self.entries.len())
            .ok_or_else(|| corrupt("table : position de bloc invalide"))?;
        Ok(offset)
    }

    /// Un curseur sur les entrées, à partir du début du bloc `block`.
    fn entries_from(&self, block: usize) -> Result<Entries<'a>, StoreError> {
        let start = self.block_start(block)?;
        Ok(Entries {
            cursor: Cursor::new(&self.entries[start..]),
            ordinal: block * BLOCK,
            end: self.count,
            key: Vec::new(),
        })
    }

    /// Première clé du bloc `block` (stockée en entier).
    fn first_key(&self, block: usize) -> Result<&'a [u8], StoreError> {
        let start = self.block_start(block)?;
        let mut cursor = Cursor::new(&self.entries[start..]);
        if cursor.varint()? != 0 {
            return Err(corrupt("table : début de bloc compressé"));
        }
        let len = cursor.varint_usize()?;
        cursor.bytes(len)
    }

    /// Cherche une clé. Renvoie son ordinal et sa charge utile.
    pub fn get(&self, key: &[u8]) -> Result<Option<(u32, &'a [u8])>, StoreError> {
        if self.count == 0 {
            return Ok(None);
        }
        // Dernier bloc dont la première clé est <= key.
        let (mut lo, mut hi) = (0, self.blocks);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if self.first_key(mid)? <= key {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let mut entries = self.entries_from(lo)?;
        entries.end = entries.end.min((lo + 1) * BLOCK);
        while let Some((ordinal, k, payload)) = entries.next_entry()? {
            match k.cmp(key) {
                std::cmp::Ordering::Equal => return Ok(Some((ordinal, payload))),
                std::cmp::Ordering::Greater => return Ok(None),
                std::cmp::Ordering::Less => {}
            }
        }
        Ok(None)
    }

    /// L'entrée d'ordinal `ordinal` : (clé, charge utile).
    pub fn nth(&self, ordinal: u32) -> Result<(Vec<u8>, &'a [u8]), StoreError> {
        let ordinal = ordinal as usize;
        if ordinal >= self.count {
            return Err(corrupt("table : ordinal hors limites"));
        }
        let mut entries = self.entries_from(ordinal / BLOCK)?;
        while let Some((o, key, payload)) = entries.next_entry()? {
            if o as usize == ordinal {
                return Ok((key.to_vec(), payload));
            }
        }
        Err(corrupt("table : entrée introuvable"))
    }

    /// Parcourt toutes les entrées dans l'ordre (servira au jalon 3 pour la
    /// tolérance aux fautes, qui parcourt le vocabulaire).
    pub fn for_each(&self, mut f: impl FnMut(u32, &[u8], &'a [u8])) -> Result<(), StoreError> {
        if self.count == 0 {
            return Ok(());
        }
        let mut entries = self.entries_from(0)?;
        while let Some((ordinal, key, payload)) = entries.next_entry()? {
            f(ordinal, key, payload);
        }
        Ok(())
    }

    /// Un curseur sur toutes les entrées, dans l'ordre. Contrairement à
    /// [`Self::for_each`], on peut faire avancer plusieurs curseurs à la fois :
    /// c'est ce qu'il faut pour fusionner les vocabulaires de plusieurs
    /// segments (jalon 5).
    pub fn iter(&self) -> Result<Iter<'a>, StoreError> {
        Ok(Iter {
            entries: if self.count == 0 {
                None
            } else {
                Some(self.entries_from(0)?)
            },
        })
    }
}

/// Curseur public sur les entrées d'une table (voir [`Table::iter`]).
pub struct Iter<'a> {
    entries: Option<Entries<'a>>,
}

impl<'a> Iter<'a> {
    /// L'entrée suivante : (ordinal, clé, charge utile). La clé n'est valable
    /// que jusqu'à l'appel suivant (elle est reconstruite dans un tampon).
    pub fn next_entry(&mut self) -> Result<Option<Entry<'_, 'a>>, StoreError> {
        match &mut self.entries {
            None => Ok(None),
            Some(entries) => entries.next_entry(),
        }
    }
}

/// Décodage séquentiel des entrées. La clé courante est reconstruite dans un
/// tampon réutilisé (préfixe de la précédente + suffixe).
struct Entries<'a> {
    cursor: Cursor<'a>,
    ordinal: usize,
    end: usize,
    key: Vec<u8>,
}

/// Une entrée décodée : (ordinal, clé, charge utile).
type Entry<'k, 'a> = (u32, &'k [u8], &'a [u8]);

impl<'a> Entries<'a> {
    fn next_entry(&mut self) -> Result<Option<Entry<'_, 'a>>, StoreError> {
        if self.ordinal >= self.end {
            return Ok(None);
        }
        let shared = self.cursor.varint_usize()?;
        if (self.ordinal.is_multiple_of(BLOCK) && shared != 0) || shared > self.key.len() {
            return Err(corrupt("table : préfixe partagé invalide"));
        }
        let suffix_len = self.cursor.varint_usize()?;
        let suffix = self.cursor.bytes(suffix_len)?;
        self.key.truncate(shared);
        self.key.extend_from_slice(suffix);
        let payload_len = self.cursor.varint_usize()?;
        let payload = self.cursor.bytes(payload_len)?;
        let ordinal = self.ordinal as u32;
        self.ordinal += 1;
        Ok(Some((ordinal, &self.key, payload)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(keys: &[&str]) -> Vec<u8> {
        let mut w = Writer::new();
        for (i, k) in keys.iter().enumerate() {
            w.push(k.as_bytes(), &(i as u32).to_le_bytes());
        }
        w.finish()
    }

    #[test]
    fn recherche_et_ordinal() {
        let bytes = build(&["calcul", "calculatric", "calibr", "fourier", "zèbre"]);
        let t = Table::parse(&bytes).unwrap();
        assert_eq!(t.len(), 5);
        let (ord, payload) = t.get(b"calibr").unwrap().unwrap();
        assert_eq!(ord, 2);
        assert_eq!(payload, 2u32.to_le_bytes());
        assert_eq!(t.get("zèbre".as_bytes()).unwrap().unwrap().0, 4);
        assert_eq!(t.get(b"calc").unwrap(), None);
        assert_eq!(t.get(b"a").unwrap(), None);
        assert_eq!(t.get(b"zzz").unwrap(), None);
        assert_eq!(t.nth(1).unwrap().0, b"calculatric");
        assert!(t.nth(5).is_err());
    }

    #[test]
    fn prefixes_partages() {
        // « calculatric » ne stocke que « atric » : la table est plus petite
        // que la somme des clés.
        let keys: Vec<String> = (0..100).map(|i| format!("transformation{i:03}")).collect();
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        let bytes = build(&refs);
        let raw: usize = keys.iter().map(String::len).sum();
        assert!(bytes.len() < raw, "{} >= {raw}", bytes.len());
    }

    #[test]
    fn plusieurs_blocs() {
        let keys: Vec<String> = (0..1000).map(|i| format!("terme{i:05}")).collect();
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        let bytes = build(&refs);
        let t = Table::parse(&bytes).unwrap();
        for (i, k) in keys.iter().enumerate() {
            assert_eq!(t.get(k.as_bytes()).unwrap().map(|e| e.0), Some(i as u32), "{k}");
            assert_eq!(t.nth(i as u32).unwrap().0, k.as_bytes());
        }
        assert_eq!(t.get(b"terme00999x").unwrap(), None);
        let mut seen = Vec::new();
        t.for_each(|o, k, _| seen.push((o, String::from_utf8(k.to_vec()).unwrap())))
            .unwrap();
        assert_eq!(seen.len(), 1000);
        assert!(
            seen.iter()
                .enumerate()
                .all(|(i, (o, k))| *o as usize == i && *k == keys[i])
        );
        // Le curseur public voit exactement la même chose.
        let mut iter = t.iter().unwrap();
        let mut again = Vec::new();
        while let Some((o, k, _)) = iter.next_entry().unwrap() {
            again.push((o, String::from_utf8(k.to_vec()).unwrap()));
        }
        assert_eq!(again, seen);
    }

    #[test]
    fn table_vide() {
        let bytes = Writer::new().finish();
        let t = Table::parse(&bytes).unwrap();
        assert!(t.is_empty());
        assert_eq!(t.get(b"x").unwrap(), None);
        t.for_each(|_, _, _| panic!("aucune entrée")).unwrap();
    }

    #[test]
    #[should_panic(expected = "non triées")]
    fn refuse_les_cles_non_triees() {
        build(&["b", "a"]);
    }

    #[test]
    fn octets_abimes_sans_panique() {
        // Sans CRC (vérifié plus haut, dans le segment), une table abîmée doit
        // donner une erreur ou un résultat faux, mais jamais une panique.
        let keys: Vec<String> = (0..40).map(|i| format!("mot{i:02}")).collect();
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        let good = build(&refs);
        let exercise = |bytes: &[u8]| {
            if let Ok(t) = Table::parse(bytes) {
                let _ = t.get(b"mot17");
                let _ = t.get(b"zzz");
                let _ = t.nth(20);
                let _ = t.for_each(|_, _, _| {});
            }
        };
        for i in 0..good.len() {
            for flip in [0x01u8, 0x80, 0xFF] {
                let mut bad = good.clone();
                bad[i] ^= flip;
                exercise(&bad);
            }
        }
        for len in 0..good.len() {
            exercise(&good[..len]);
        }
    }
}
