//! Hachage rapide pour les tables internes de l'indexation (jalon 7).
//!
//! Les `HashMap` de la bibliothèque standard utilisent SipHash-1-3 : un
//! hachage conçu pour résister aux attaques par collisions (un serveur web
//! qui reçoit des clés choisies par un adversaire). Il coûte cher sur des
//! clés courtes, et l'indexation en fait des dizaines de millions de
//! recherches (une par token).
//!
//! Ici, on utilise **FxHash**, celui du compilateur Rust : une rotation, un
//! « ou exclusif » et une multiplication par mot de 8 octets. Il n'offre
//! aucune protection contre des collisions fabriquées exprès ; le pire cas
//! serait un fichier conçu pour ralentir sa propre indexation, sans autre
//! conséquence. Les tables qui ne sont pas sur le chemin chaud gardent le
//! hachage par défaut.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Constante multiplicative de FxHash (partie fractionnaire du nombre d'or
/// sur 64 bits, rendue impaire).
const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

#[derive(Default, Clone, Copy)]
pub struct FxHasher {
    hash: u64,
}

impl FxHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(SEED);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.add(u64::from_le_bytes(*chunk));
        }
        if !rest.is_empty() {
            let mut last = [0u8; 8];
            last[..rest.len()].copy_from_slice(rest);
            // La longueur entre dans le mot : « ab » et « ab\0 » diffèrent.
            self.add(u64::from_le_bytes(last) ^ ((rest.len() as u64) << 56));
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }
}

pub type FxBuildHasher = BuildHasherDefault<FxHasher>;
pub type FxHashMap<K, V> = HashMap<K, V, FxBuildHasher>;
pub type FxHashSet<K> = HashSet<K, FxBuildHasher>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, Hash};

    fn hash<T: Hash + ?Sized>(value: &T) -> u64 {
        FxBuildHasher::default().hash_one(value)
    }

    #[test]
    fn deterministe_et_discriminant() {
        assert_eq!(hash("calcul"), hash("calcul"));
        assert_ne!(hash("calcul"), hash("calculs"));
        assert_ne!(hash("ab"), hash("ab\0"));
        assert_ne!(hash(&1u32), hash(&2u32));
        let mut m: FxHashMap<&str, u32> = FxHashMap::default();
        for (i, w) in ["a", "b", "transformée", "fourier"].iter().enumerate() {
            m.insert(w, i as u32);
        }
        assert_eq!(m["transformée"], 2);
    }
}
