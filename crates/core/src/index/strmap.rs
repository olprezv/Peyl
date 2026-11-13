//! Table chaîne → valeur, chaînes rangées bout à bout (jalon 9).
//!
//! Le cache de mots d'un [`super::Analyzer`] contient une centaine de milliers
//! de mots. Avec une `HashMap<Box<str>, V>`, chaque mot est une petite
//! allocation à part, et la comparer oblige à suivre un pointeur : environ
//! 180 octets par forme écrite en tout, mesurés. Ici :
//!
//! ```text
//! text    : "calculCalculdonnéestransform…"      toutes les clés, bout à bout
//! entries : [(début, longueur, hachage, valeur), …]   dans l'ordre d'insertion
//! slots   : [0, 3, 0, 1, 0, 0, 2, …]              0 = vide, sinon n° d'entrée + 1
//! ```
//!
//! - **Adressage ouvert** avec sondage linéaire, table de taille puissance de
//!   deux, remplie au plus à moitié : une recherche lit le plus souvent une
//!   seule case, puis une entrée.
//! - **Le hachage est gardé dans l'entrée** : on compare d'abord les 64 bits du
//!   hachage, et l'on ne lit la chaîne (dans `text`) que s'ils sont égaux.
//! - **Le numéro d'entrée** (l'ordre d'insertion) sert de numéro au mot : le
//!   cache n'a pas besoin d'une autre table pour retrouver la clé.
//! - **Pas de suppression** : le cache est vidé d'un coup quand il devient trop
//!   gros.
//!
//! Le hachage est FxHash (`crate::hash`), et l'indice de case vient de ses
//! bits de poids fort après une multiplication de Fibonacci, qui répartit bien
//! même des hachages proches.

use std::hash::Hasher;

use crate::hash::FxHasher;

#[derive(Debug, Clone, Copy)]
struct Entry<V> {
    start: u32,
    len: u32,
    hash: u64,
    value: V,
}

#[derive(Debug)]
pub(crate) struct StrMap<V> {
    text: String,
    entries: Vec<Entry<V>>,
    slots: Vec<u32>,
    /// `64 - log2(slots.len())` : l'indice d'une case est `h >> shift`.
    shift: u32,
}

impl<V> Default for StrMap<V> {
    fn default() -> Self {
        StrMap {
            text: String::new(),
            entries: Vec::new(),
            slots: Vec::new(),
            shift: 64,
        }
    }
}

fn hash(key: &str) -> u64 {
    let mut h = FxHasher::default();
    h.write(key.as_bytes());
    h.finish()
}

impl<V: Copy> StrMap<V> {
    /// Nombre de clés.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Mémoire occupée (capacités réservées), en octets.
    pub(crate) fn bytes(&self) -> usize {
        self.text.capacity()
            + self.entries.capacity() * std::mem::size_of::<Entry<V>>()
            + self.slots.capacity() * 4
    }

    fn slot_of(&self, h: u64) -> usize {
        (h.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> self.shift) as usize
    }

    /// Le numéro d'entrée de `key`, s'il est présent.
    fn find(&self, key: &str, h: u64) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut i = self.slot_of(h);
        loop {
            let slot = self.slots[i];
            if slot == 0 {
                return None;
            }
            let e = &self.entries[slot as usize - 1];
            if e.hash == h && &self.text[e.start as usize..(e.start + e.len) as usize] == key {
                return Some(slot - 1);
            }
            i = (i + 1) & mask;
        }
    }

    /// La valeur de `key`.
    pub(crate) fn get(&self, key: &str) -> Option<V> {
        self.find(key, hash(key)).map(|e| self.entries[e as usize].value)
    }

    /// Le numéro d'entrée de `key`, s'il est présent.
    pub(crate) fn position(&self, key: &str) -> Option<u32> {
        self.find(key, hash(key))
    }

    /// La clé de l'entrée `entry`.
    pub(crate) fn key(&self, entry: u32) -> &str {
        let e = &self.entries[entry as usize];
        &self.text[e.start as usize..(e.start + e.len) as usize]
    }

    /// Ajoute `key`, qui doit être absente ; renvoie son numéro d'entrée.
    pub(crate) fn insert_new(&mut self, key: &str, value: V) -> u32 {
        debug_assert!(self.position(key).is_none());
        if 2 * (self.entries.len() + 1) > self.slots.len() {
            self.grow();
        }
        let h = hash(key);
        let entry = self.entries.len() as u32;
        let start = u32::try_from(self.text.len()).expect("cache de mots trop grand");
        self.text.push_str(key);
        self.entries.push(Entry {
            start,
            len: key.len() as u32,
            hash: h,
            value,
        });
        self.place(h, entry);
        entry
    }

    fn place(&mut self, h: u64, entry: u32) {
        let mask = self.slots.len() - 1;
        let mut i = self.slot_of(h);
        while self.slots[i] != 0 {
            i = (i + 1) & mask;
        }
        self.slots[i] = entry + 1;
    }

    fn grow(&mut self) {
        let size = (2 * self.slots.len()).max(64);
        self.slots = vec![0; size];
        self.shift = 64 - size.trailing_zeros();
        for entry in 0..self.entries.len() {
            let h = self.entries[entry].hash;
            self.place(h, entry as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_recherche_et_croissance() {
        let mut map: StrMap<u32> = StrMap::default();
        assert_eq!(map.get("x"), None);
        let words: Vec<String> = (0..5000).map(|i| format!("mot{i}")).collect();
        for (i, w) in words.iter().enumerate() {
            assert_eq!(map.insert_new(w, i as u32 * 7), i as u32);
        }
        assert_eq!(map.len(), 5000);
        for (i, w) in words.iter().enumerate() {
            assert_eq!(map.get(w), Some(i as u32 * 7));
            assert_eq!(map.position(w), Some(i as u32));
            assert_eq!(map.key(i as u32), w);
        }
        for absent in ["", "mot", "mot5000", "Mot1", "mot1 "] {
            assert_eq!(map.get(absent), None, "{absent:?}");
        }
    }

    #[test]
    fn cle_vide_et_unicode() {
        let mut map: StrMap<()> = StrMap::default();
        map.insert_new("", ());
        map.insert_new("données", ());
        map.insert_new("e\u{301}", ());
        assert_eq!(map.position(""), Some(0));
        assert_eq!(map.position("données"), Some(1));
        assert_eq!(map.position("é"), None);
        assert_eq!(map.key(2), "e\u{301}");
    }
}
