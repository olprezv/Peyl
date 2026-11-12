//! Localisation d'un passage : page (PDF), ligne (texte, image), paragraphe
//! (DOCX) ou diapositive (PPTX).

use std::fmt;

/// L'unité de découpage d'un document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitKind {
    Page,
    Line,
    /// Un paragraphe de traitement de texte : un DOCX n'a pas de pages, leur
    /// découpage dépend de la mise en page à l'affichage.
    Paragraph,
    Slide,
}

/// Une localisation lisible, numérotée à partir de 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Location {
    Page(u32),
    Line(u32),
    Paragraph(u32),
    Slide(u32),
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Location::Page(n) => write!(f, "page {n}"),
            Location::Line(n) => write!(f, "ligne {n}"),
            Location::Paragraph(n) => write!(f, "paragraphe {n}"),
            Location::Slide(n) => write!(f, "diapo {n}"),
        }
    }
}

/// Passage d'une position de token à son unité (page ou ligne).
///
/// On ne stocke que la position du premier token de chaque unité, dans
/// l'ordre : `[0, 412, 980]` signifie que la page 2 commence à la position 412.
/// La recherche se fait par dichotomie, en O(log n).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationMap {
    kind: UnitKind,
    starts: Vec<u32>,
}

impl LocationMap {
    /// `starts` doit être croissant au sens large (une unité vide a le même
    /// début que la suivante).
    pub fn new(kind: UnitKind, starts: Vec<u32>) -> Self {
        debug_assert!(starts.windows(2).all(|w| w[0] <= w[1]));
        LocationMap { kind, starts }
    }

    pub fn kind(&self) -> UnitKind {
        self.kind
    }

    pub fn unit_count(&self) -> usize {
        self.starts.len()
    }

    /// Position du premier token de chaque unité.
    pub fn starts(&self) -> &[u32] {
        &self.starts
    }

    /// L'unité qui contient la position `pos`.
    pub fn locate(&self, pos: u32) -> Option<Location> {
        // nombre d'unités qui commencent avant ou à `pos` = numéro de l'unité
        let n = self.starts.partition_point(|&s| s <= pos);
        if n == 0 {
            return None;
        }
        let n = n as u32;
        Some(match self.kind {
            UnitKind::Page => Location::Page(n),
            UnitKind::Line => Location::Line(n),
            UnitKind::Paragraph => Location::Paragraph(n),
            UnitKind::Slide => Location::Slide(n),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localise_par_dichotomie() {
        let map = LocationMap::new(UnitKind::Page, vec![0, 412, 980]);
        assert_eq!(map.locate(0), Some(Location::Page(1)));
        assert_eq!(map.locate(411), Some(Location::Page(1)));
        assert_eq!(map.locate(412), Some(Location::Page(2)));
        assert_eq!(map.locate(5000), Some(Location::Page(3)));
    }

    #[test]
    fn unites_vides() {
        // lignes 2 et 3 vides : le token 2 est sur la ligne 4
        let map = LocationMap::new(UnitKind::Line, vec![0, 2, 2, 2]);
        assert_eq!(map.locate(1), Some(Location::Line(1)));
        assert_eq!(map.locate(2), Some(Location::Line(4)));
        assert_eq!(LocationMap::new(UnitKind::Line, vec![]).locate(0), None);
    }

    #[test]
    fn affichage() {
        assert_eq!(Location::Page(3).to_string(), "page 3");
        assert_eq!(Location::Line(12).to_string(), "ligne 12");
        assert_eq!(Location::Paragraph(4).to_string(), "paragraphe 4");
        assert_eq!(Location::Slide(7).to_string(), "diapo 7");
    }
}
