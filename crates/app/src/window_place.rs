//! Jalon 18 : la place de l'explorateur (position, taille, agrandi), retenue
//! d'une ouverture à l'autre dans `<dossier de données>/fenetre.json`.
//!
//! Tout est en **pixels physiques**, ceux que donne Windows : la conversion en
//! pixels logiques dépendrait de l'écran (deux écrans peuvent avoir deux
//! échelles différentes). La fenêtre est créée cachée, placée, puis montrée.
//!
//! Sans Tauri : la logique (lecture, vérification) se teste seule.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// La place « normale » de la fenêtre (ni agrandie ni réduite), et si elle
/// était agrandie : on rouvre agrandi, et la restauration retrouve cette taille.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowPlace {
    /// Coin haut gauche du cadre extérieur.
    pub x: i32,
    pub y: i32,
    /// Taille intérieure (sans le cadre).
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub maximized: bool,
}

/// Un écran (ou sa zone de travail), en pixels physiques.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// La bande du haut de la fenêtre (barre de titre) qui doit rester à l'écran
/// pour qu'on puisse la saisir et la déplacer.
const TITLE_BAND: i64 = 32;
/// Largeur minimale de cette bande visible sur un même écran.
const MIN_VISIBLE_WIDTH: i64 = 120;
/// Au-delà, la valeur est absurde (fichier abîmé) : Windows plafonne à 32 767.
const MAX_SIDE: u32 = 32_767;

impl WindowPlace {
    pub fn load(path: &Path) -> Option<WindowPlace> {
        let bytes = fs::read(path).ok()?;
        let place: WindowPlace =
            serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).ok()?;
        place.sane().then_some(place)
    }

    /// Enregistre, de façon atomique (comme `home.json`).
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)
    }

    /// Des dimensions plausibles. Une fenêtre réduite est placée par Windows en
    /// (-32000, -32000) : ce n'est pas une place à retenir.
    pub fn sane(&self) -> bool {
        (1..=MAX_SIDE).contains(&self.width)
            && (1..=MAX_SIDE).contains(&self.height)
            && self.x > -30_000
            && self.y > -30_000
            && self.x < 30_000
            && self.y < 30_000
    }

    /// Ce rectangle couvre-t-il la zone de travail d'un écran, comme une fenêtre
    /// agrandie ? Windows (via tao) envoie `Moved` **avant** de noter la fenêtre
    /// agrandie (`WM_WINDOWPOSCHANGED` puis `WM_SIZE`) : au moment de ce `Moved`,
    /// `is_maximized` est encore faux et la taille est déjà celle de l'écran. Ne
    /// pas retenir un tel rectangle comme place normale rend l'ordre des
    /// événements indifférent. Agrandie, la largeur intérieure est celle de
    /// l'écran (les bords passent dehors) et la hauteur celle de l'écran moins la
    /// barre de titre.
    pub fn covers_screen(&self, screens: &[Rect]) -> bool {
        // L'écran où elle est (celui de sa barre de titre), pas un plus petit à côté.
        screens.iter().any(|s| {
            self.fits(std::slice::from_ref(s))
                && u64::from(self.width) + 16 >= u64::from(s.width)
                && u64::from(self.height) * 100 >= u64::from(s.height) * 85
        })
    }

    /// Plus grande que l'écran de sa barre de titre (résolution baissée depuis) :
    /// ramenée à sa taille.
    pub fn clamped(mut self, screens: &[Rect]) -> WindowPlace {
        if let Some(s) = screens.iter().find(|s| self.fits(std::slice::from_ref(s))) {
            self.width = self.width.min(s.width);
            self.height = self.height.min(s.height);
        }
        self
    }

    /// La barre de titre retombe-t-elle sur l'un de ces écrans ? Sinon (écran
    /// débranché, résolution changée), la fenêtre serait inatteignable : on la
    /// recentre plutôt.
    pub fn fits(&self, screens: &[Rect]) -> bool {
        if !self.sane() {
            return false;
        }
        let (left, right) = (i64::from(self.x), i64::from(self.x) + i64::from(self.width));
        let (top, bottom) = (i64::from(self.y), i64::from(self.y) + TITLE_BAND);
        screens.iter().any(|s| {
            let (sl, sr) = (i64::from(s.x), i64::from(s.x) + i64::from(s.width));
            let (st, sb) = (i64::from(s.y), i64::from(s.y) + i64::from(s.height));
            let w = right.min(sr) - left.max(sl);
            let h = bottom.min(sb) - top.max(st);
            w >= MIN_VISIBLE_WIDTH && h >= TITLE_BAND / 2
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_HD: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };

    fn place(x: i32, y: i32) -> WindowPlace {
        WindowPlace {
            x,
            y,
            width: 1120,
            height: 720,
            maximized: false,
        }
    }

    #[test]
    fn sur_l_ecran_ou_pas() {
        assert!(place(100, 100).fits(&[FULL_HD]));
        // Presque tout à droite : il reste 120 px de barre de titre.
        assert!(place(1800, 100).fits(&[FULL_HD]));
        assert!(!place(1850, 100).fits(&[FULL_HD]), "70 px seulement");
        // Barre de titre au-dessus de l'écran.
        assert!(!place(100, -40).fits(&[FULL_HD]));
        // Sur un deuxième écran à gauche, débranché depuis.
        let left = Rect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert!(place(-1500, 200).fits(&[left, FULL_HD]));
        assert!(!place(-1500, 200).fits(&[FULL_HD]));
        assert!(!place(100, 100).fits(&[]), "aucun écran connu");
    }

    #[test]
    fn agrandie_jamais_retenue_comme_normale() {
        // Écran 1920 × 1080, barre des tâches de 40 px : zone 1920 × 1040.
        // Agrandie à 100 % : cadre en (-8, -8), intérieur 1920 × 1009.
        let maximized = WindowPlace {
            x: -8,
            y: -8,
            width: 1920,
            height: 1009,
            maximized: false,
        };
        assert!(maximized.covers_screen(&[FULL_HD]));
        // À 150 %, la barre de titre est plus haute : 1920 × 994.
        assert!(
            WindowPlace {
                height: 994,
                ..maximized
            }
            .covers_screen(&[FULL_HD])
        );
        // Une moitié d'écran (ancrage à gauche), ou la taille par défaut : retenues.
        assert!(
            !WindowPlace {
                width: 960,
                ..maximized
            }
            .covers_screen(&[FULL_HD])
        );
        assert!(!place(100, 100).covers_screen(&[FULL_HD]));
        // 1920 × 1009 sur un écran 2560 × 1400 : pas agrandie, même si un autre
        // écran fait 1920 de large.
        let wide = Rect {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1400,
        };
        assert!(
            !WindowPlace {
                x: 2000,
                y: 50,
                ..maximized
            }
            .covers_screen(&[FULL_HD, wide])
        );
        // Agrandie sur l'écran de gauche, grand ou non.
        let big = Rect {
            x: -2560,
            y: 0,
            width: 2560,
            height: 1400,
        };
        assert!(
            WindowPlace {
                x: -2568,
                width: 2560,
                height: 1369,
                ..maximized
            }
            .covers_screen(&[big, FULL_HD])
        );
    }

    #[test]
    fn ramenee_a_la_taille_de_l_ecran() {
        let huge = WindowPlace {
            width: 2500,
            height: 1400,
            ..place(0, 0)
        };
        let c = huge.clamped(&[FULL_HD]);
        assert_eq!((c.width, c.height), (1920, 1040));
        assert_eq!(place(100, 100).clamped(&[FULL_HD]), place(100, 100));
    }

    #[test]
    fn reduite_ou_absurde() {
        assert!(!place(-32000, -32000).sane());
        assert!(
            !WindowPlace {
                width: 0,
                ..place(0, 0)
            }
            .sane()
        );
        assert!(
            !WindowPlace {
                height: 100_000,
                ..place(0, 0)
            }
            .sane()
        );
    }

    #[test]
    fn enregistre_puis_relit() {
        let dir = std::env::temp_dir().join("indexfiles-fenetre-tests");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("fenetre.json");
        assert_eq!(WindowPlace::load(&path), None, "absent");
        let p = WindowPlace {
            maximized: true,
            ..place(-8, 12)
        };
        p.save(&path).unwrap();
        assert_eq!(WindowPlace::load(&path), Some(p));
        // BOM toléré, champ `maximized` facultatif.
        fs::write(
            &path,
            b"\xEF\xBB\xBF{\"x\":1,\"y\":2,\"width\":800,\"height\":600}",
        )
        .unwrap();
        assert_eq!(
            WindowPlace::load(&path),
            Some(WindowPlace {
                x: 1,
                y: 2,
                width: 800,
                height: 600,
                maximized: false
            })
        );
        // Abîmé ou réduit : ignoré.
        fs::write(&path, b"{\"x\":").unwrap();
        assert_eq!(WindowPlace::load(&path), None);
        place(-32000, -32000).save(&path).unwrap();
        assert_eq!(WindowPlace::load(&path), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
