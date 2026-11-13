//! CRC-32 (polynôme IEEE 802.3, celui de zip, PNG et Ethernet).
//!
//! Chaque section du fichier d'index porte son CRC. À l'ouverture, on le
//! recalcule : un seul bit modifié (disque défaillant, copie interrompue…)
//! change le CRC, et le fichier est refusé au lieu d'être lu de travers.
//!
//! Version « table » classique : 256 valeurs précalculées à la compilation,
//! un octet traité par étape.

const POLY: u32 = 0xEDB8_8320; // polynôme 0x04C11DB7 en ordre de bits inversé

const TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { POLY ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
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
        let mut crc = self.0;
        for &byte in data {
            crc = TABLE[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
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

    #[test]
    fn un_bit_change_tout() {
        assert_ne!(crc32(b"index"), crc32(b"indey"));
    }
}
