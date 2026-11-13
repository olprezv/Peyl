//! Entiers à longueur variable (« varint », format LEB128 non signé) et
//! lecture bornée d'un tampon d'octets.
//!
//! Un varint stocke 7 bits par octet ; le bit de poids fort vaut 1 s'il reste
//! des octets à lire. Les petits nombres prennent donc peu de place :
//!
//! ```text
//!         3  → 03                (1 octet au lieu de 4 ou 8)
//!       300  → AC 02             (300 = 0b10_0101100 → 0101100|1, 0000010|0)
//!   1 000 000 → C0 84 3D
//! ```
//!
//! Combiné au codage par écarts (on stocke `doc - doc_précédent` plutôt que
//! `doc`), la plupart des valeurs d'une liste de postings tiennent sur un octet.

use super::{StoreError, corrupt};

/// Ajoute `v` à `out` sous forme de varint.
pub fn put(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// Lecture séquentielle d'un tampon. Toute lecture vérifie les bornes : un
/// fichier abîmé donne une erreur, jamais une panique.
#[derive(Debug, Clone)]
pub struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Cursor { data, pos: 0 }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// Les octets non encore lus.
    pub fn rest(&self) -> &'a [u8] {
        &self.data[self.pos.min(self.data.len())..]
    }

    pub fn varint(&mut self) -> Result<u64, StoreError> {
        let mut value: u64 = 0;
        for i in 0..10 {
            let byte = *self.data.get(self.pos).ok_or_else(|| corrupt("varint tronqué"))?;
            self.pos += 1;
            let payload = u64::from(byte & 0x7F);
            // Le 10e octet ne peut porter que le 64e bit.
            if i == 9 && payload > 1 {
                return Err(corrupt("varint dépasse 64 bits"));
            }
            value |= payload << (7 * i);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(corrupt("varint trop long"))
    }

    /// Saute `n` varints sans les décoder (jalon 9) : il suffit de compter les
    /// octets qui en terminent un (bit de poids fort à 0), 8 octets à la fois.
    /// Les valeurs sautées ne sont pas vérifiées (le CRC de la section l'a été à
    /// l'ouverture) ; un tampon trop court donne toujours une erreur.
    pub fn skip_varints(&mut self, n: u32) -> Result<(), StoreError> {
        let rest = self.rest();
        let mut left = n;
        let mut i = 0;
        while left > 8 && i + 8 <= rest.len() {
            let word = u64::from_le_bytes(rest[i..i + 8].try_into().unwrap());
            let ends = (!word & 0x8080_8080_8080_8080).count_ones();
            if ends >= left {
                break;
            }
            left -= ends;
            i += 8;
        }
        while left > 0 {
            let byte = *rest.get(i).ok_or_else(|| corrupt("varint tronqué"))?;
            i += 1;
            if byte & 0x80 == 0 {
                left -= 1;
            }
        }
        self.pos += i;
        Ok(())
    }

    pub fn varint_u32(&mut self) -> Result<u32, StoreError> {
        u32::try_from(self.varint()?).map_err(|_| corrupt("valeur hors limites (u32)"))
    }

    pub fn varint_usize(&mut self) -> Result<usize, StoreError> {
        usize::try_from(self.varint()?).map_err(|_| corrupt("valeur hors limites (usize)"))
    }

    pub fn u8(&mut self) -> Result<u8, StoreError> {
        Ok(self.bytes(1)?[0])
    }

    pub fn u32_le(&mut self) -> Result<u32, StoreError> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    pub fn u64_le(&mut self) -> Result<u64, StoreError> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }

    /// Les `n` octets suivants.
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], StoreError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| corrupt("données tronquées"))?;
        let out = &self.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sauter n varints laisse le curseur exactement où l'aurait laissé le
    /// décodage de ces n valeurs (petites, grandes, mêlées, par blocs de 8 ou
    /// non) ; un tampon trop court donne une erreur.
    #[test]
    fn sauter_sans_decoder() {
        let mut state = 0x2545_F491u64;
        let values: Vec<u64> = (0..2000)
            .map(|i| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                match i % 4 {
                    0 => state % 100,
                    1 => state % 20_000,
                    2 => state >> (state % 60),
                    _ => 1,
                }
            })
            .collect();
        let mut buf = Vec::new();
        for &v in &values {
            put(&mut buf, v);
        }
        for n in [0usize, 1, 7, 8, 9, 15, 16, 17, 100, 1999] {
            let mut decoded = Cursor::new(&buf);
            for _ in 0..n {
                decoded.varint().unwrap();
            }
            let mut skipped = Cursor::new(&buf);
            skipped.skip_varints(n as u32).unwrap();
            assert_eq!(skipped.pos(), decoded.pos(), "n = {n}");
            assert_eq!(skipped.varint().unwrap(), values[n]);
        }
        let mut all = Cursor::new(&buf);
        all.skip_varints(2000).unwrap();
        assert!(all.is_empty());
        assert!(Cursor::new(&buf).skip_varints(2001).is_err());
        assert!(Cursor::new(&[0x80, 0x80]).skip_varints(1).is_err());
    }

    fn encode(v: u64) -> Vec<u8> {
        let mut out = Vec::new();
        put(&mut out, v);
        out
    }

    #[test]
    fn exemples_connus() {
        assert_eq!(encode(0), [0x00]);
        assert_eq!(encode(3), [0x03]);
        assert_eq!(encode(127), [0x7F]);
        assert_eq!(encode(128), [0x80, 0x01]);
        assert_eq!(encode(300), [0xAC, 0x02]);
        assert_eq!(encode(1_000_000), [0xC0, 0x84, 0x3D]);
        assert_eq!(encode(u64::MAX).len(), 10);
    }

    #[test]
    fn aller_retour() {
        let values = [
            0,
            1,
            127,
            128,
            16_383,
            16_384,
            u32::MAX as u64,
            u64::MAX - 1,
            u64::MAX,
        ];
        let mut buf = Vec::new();
        for &v in &values {
            put(&mut buf, v);
        }
        let mut cur = Cursor::new(&buf);
        for &v in &values {
            assert_eq!(cur.varint().unwrap(), v);
        }
        assert!(cur.is_empty());
    }

    #[test]
    fn entrees_invalides() {
        assert!(Cursor::new(&[]).varint().is_err());
        assert!(Cursor::new(&[0x80]).varint().is_err()); // tronqué
        assert!(Cursor::new(&[0xFF; 11]).varint().is_err()); // trop long
        assert!(
            Cursor::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x02])
                .varint()
                .is_err()
        );
        assert!(
            Cursor::new(&encode(u64::from(u32::MAX) + 1))
                .varint_u32()
                .is_err()
        );
        let mut cur = Cursor::new(&[1, 2, 3]);
        assert!(cur.bytes(4).is_err());
        assert_eq!(cur.bytes(3).unwrap(), [1, 2, 3]);
        assert!(cur.u8().is_err());
    }
}
