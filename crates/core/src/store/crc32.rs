//! CRC-32 (polynôme IEEE 802.3, celui de zip, PNG et Ethernet).
//!
//! Chaque section du fichier d'index porte son CRC. À l'ouverture, on le
//! recalcule : un seul bit modifié (disque défaillant, copie interrompue…)
//! change le CRC, et le fichier est refusé au lieu d'être lu de travers.
//!
//! Version « slicing-by-16 » (jalon 8) : 16 tables de 256 valeurs,
//! précalculées à la compilation, et 16 octets traités par étape. Jusqu'au
//! jalon 7, une seule table et un octet par étape : l'ouverture d'un index de
//! 100 Mo passait l'essentiel de son temps dans ce calcul.
//!
//! Le principe : le CRC est linéaire. L'effet d'un octet sur le CRC ne dépend
//! que de sa valeur et du nombre d'octets qui le suivent dans le bloc. La
//! table `k` donne l'effet d'un octet suivi de `k` octets nuls : les 16 effets
//! d'un bloc se calculent indépendamment (le processeur les mène de front),
//! puis se combinent par « ou exclusif ». Les valeurs sont exactement celles
//! de la version à une table (le format des fichiers ne change pas).

const POLY: u32 = 0xEDB8_8320; // polynôme 0x04C11DB7 en ordre de bits inversé

/// `TABLES[0]` : la table classique (effet d'un octet seul).
/// `TABLES[k]` : effet d'un octet suivi de `k` octets nuls.
const TABLES: [[u32; 256]; 16] = {
    let mut tables = [[0u32; 256]; 16];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { POLY ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        tables[0][i] = c;
        i += 1;
    }
    let mut t = 1;
    while t < 16 {
        let mut i = 0;
        while i < 256 {
            let previous = tables[t - 1][i];
            tables[t][i] = (previous >> 8) ^ tables[0][(previous & 0xFF) as usize];
            i += 1;
        }
        t += 1;
    }
    tables
};

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = Crc32::new();
    crc.update(data);
    crc.finish()
}

/// CRC-32 calculé morceau par morceau (jalon 7) : vérifier une section
/// lue par blocs, sans la garder en mémoire.
#[derive(Clone, Copy)]
pub struct Crc32(u32);

impl Crc32 {
    pub fn new() -> Self {
        Crc32(!0)
    }

    pub fn update(&mut self, data: &[u8]) {
        let t = &TABLES;
        let mut crc = self.0;
        let (blocks, rest) = data.as_chunks::<16>();
        for b in blocks {
            // Les 4 premiers octets se combinent avec le CRC courant ; l'octet
            // `j` du bloc est suivi de `15 - j` octets : table `15 - j`.
            let a = crc ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            crc = t[15][(a & 0xFF) as usize]
                ^ t[14][((a >> 8) & 0xFF) as usize]
                ^ t[13][((a >> 16) & 0xFF) as usize]
                ^ t[12][(a >> 24) as usize]
                ^ t[11][b[4] as usize]
                ^ t[10][b[5] as usize]
                ^ t[9][b[6] as usize]
                ^ t[8][b[7] as usize]
                ^ t[7][b[8] as usize]
                ^ t[6][b[9] as usize]
                ^ t[5][b[10] as usize]
                ^ t[4][b[11] as usize]
                ^ t[3][b[12] as usize]
                ^ t[2][b[13] as usize]
                ^ t[1][b[14] as usize]
                ^ t[0][b[15] as usize];
        }
        for &byte in rest {
            crc = t[0][((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
        }
        self.0 = crc;
    }

    pub fn finish(self) -> u32 {
        !self.0
    }
}

#[cfg(test)]
mod tests {
    use super::crc32;

    #[test]
    fn valeurs_de_reference() {
        // Valeur de contrôle standard du CRC-32/ISO-HDLC.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"The quick brown fox jumps over the lazy dog"), 0x414F_A339);
    }

    #[test]
    fn par_morceaux() {
        let data = b"The quick brown fox jumps over the lazy dog";
        let mut crc = super::Crc32::new();
        for chunk in data.chunks(5) {
            crc.update(chunk);
        }
        assert_eq!(crc.finish(), crc32(data));
    }

    /// La version à 16 tables donne exactement les valeurs de la version à
    /// une table (un octet par étape), pour toutes les longueurs et tous les
    /// découpages.
    #[test]
    fn identique_a_la_version_octet_par_octet() {
        fn simple(data: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &byte in data {
                crc = super::TABLES[0][((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
            }
            !crc
        }
        let mut state = 0x2545_F491u32;
        let data: Vec<u8> = (0..1000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        for len in 0..=100 {
            assert_eq!(crc32(&data[..len]), simple(&data[..len]), "longueur {len}");
            assert_eq!(crc32(&data[3..3 + len]), simple(&data[3..3 + len]));
        }
        assert_eq!(crc32(&data), simple(&data));
        for cut in [1, 7, 15, 16, 17, 333] {
            let mut crc = super::Crc32::new();
            for chunk in data.chunks(cut) {
                crc.update(chunk);
            }
            assert_eq!(crc.finish(), simple(&data), "morceaux de {cut}");
        }
    }

    #[test]
    fn un_bit_change_tout() {
        assert_ne!(crc32(b"index"), crc32(b"indey"));
    }
}
