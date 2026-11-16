//! Les couleurs de DrawingML (jalon 20) : diapositives et graphiques d'Office.
//!
//! Une couleur d'Office est rarement écrite en clair. Le plus souvent, c'est
//! une **couleur du thème** (`<a:schemeClr val="accent1">`), éventuellement
//! modifiée (`<a:lumMod val="75000"/>` : 75 % de la luminosité). Pour la
//! retrouver, il faut :
//!
//! 1. le **thème** (`ppt/theme/theme1.xml`, `<a:clrScheme>`) : douze couleurs,
//!    `dk1`, `lt1`, `dk2`, `lt2`, `accent1` à `accent6`, `hlink`, `folHlink` ;
//! 2. la **table de correspondance** du masque (`<p:clrMap bg1="lt1"
//!    tx1="dk1" …>`), qu'une diapo peut remplacer (`<p:clrMapOvr>`) : `tx1`
//!    (le texte) est le plus souvent `dk1`, mais un thème sombre l'inverse ;
//! 3. les **modificateurs**, appliqués dans l'ordre : `lumMod`, `lumOff`,
//!    `satMod`, `satOff` (en TSL : teinte, saturation, luminosité), `tint`
//!    (vers le blanc), `shade` (vers le noir). La transparence (`alpha`) est
//!    ignorée.
//!
//! `phClr` (« couleur de l'espace réservé ») vient des styles du thème : la
//! couleur réelle est celle de la référence (`<a:fillRef idx="1"><a:schemeClr
//! val="accent1"/></a:fillRef>`).
//!
//! Une couleur qu'on ne sait pas résoudre (nom inconnu, thème absent) donne
//! `None` : l'appelant décide alors de ne pas dessiner de couleurs du tout,
//! plutôt qu'une couleur fausse.
//!
//! Les couleurs sont des nombres `0xRRGGBB` : l'interface n'en reçoit jamais le
//! texte écrit dans le document.

use std::collections::HashMap;

use super::xml::{self, Event, local_name};

/// Une couleur telle qu'écrite, avant résolution.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorSpec {
    base: Base,
    mods: Vec<(Adjust, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
enum Base {
    Rgb(u32),
    /// `accent1`, `tx1`, `phClr`…
    Scheme(String),
    /// Couleur nommée que l'on ne connaît pas.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Adjust {
    LumMod,
    LumOff,
    SatMod,
    SatOff,
    Tint,
    Shade,
}

/// Le nom d'un élément de couleur de DrawingML.
pub fn is_color_element(local: &str) -> bool {
    matches!(
        local,
        "srgbClr" | "schemeClr" | "sysClr" | "prstClr" | "scrgbClr" | "hslClr"
    )
}

/// Lit une couleur au fil des événements XML : [`ColorReader::start`] sur
/// chaque début d'élément, [`ColorReader::end`] sur chaque fin. Chacun rend la
/// couleur quand elle est complète (élément vide, ou fin de l'élément).
#[derive(Debug, Default)]
pub struct ColorReader {
    current: Option<ColorSpec>,
}

impl ColorSpec {
    /// Une couleur inconnue (jamais résolue) : un emplacement à remplir.
    pub fn unknown() -> ColorSpec {
        ColorSpec {
            base: Base::Unknown,
            mods: Vec::new(),
        }
    }
}

impl ColorReader {
    pub fn start(&mut self, local: &str, attrs: &str, empty: bool) -> Option<ColorSpec> {
        if is_color_element(local) {
            let base = match local {
                "srgbClr" => hex(attrs, "val").map_or(Base::Unknown, Base::Rgb),
                "sysClr" => hex(attrs, "lastClr").map_or(Base::Unknown, Base::Rgb),
                "schemeClr" => {
                    xml::attr(attrs, "val").map_or(Base::Unknown, |v| Base::Scheme(v.into_owned()))
                }
                "prstClr" => xml::attr(attrs, "val")
                    .and_then(|v| preset(&v))
                    .map_or(Base::Unknown, Base::Rgb),
                "scrgbClr" => {
                    // Composantes linéaires en millièmes de pour cent.
                    let c = |k| to_srgb(num(attrs, k) / 100_000.0);
                    Base::Rgb(rgb(c("r"), c("g"), c("b")))
                }
                _ => Base::Unknown,
            };
            let spec = ColorSpec {
                base,
                mods: Vec::new(),
            };
            if empty {
                self.current = None;
                return Some(spec);
            }
            self.current = Some(spec);
            return None;
        }
        if let Some(spec) = self.current.as_mut() {
            let m = match local {
                "lumMod" => Some(Adjust::LumMod),
                "lumOff" => Some(Adjust::LumOff),
                "satMod" => Some(Adjust::SatMod),
                "satOff" => Some(Adjust::SatOff),
                "tint" => Some(Adjust::Tint),
                "shade" => Some(Adjust::Shade),
                _ => None,
            };
            if let Some(m) = m {
                spec.mods.push((m, num(attrs, "val") / 100_000.0));
            }
        }
        None
    }

    pub fn end(&mut self, local: &str) -> Option<ColorSpec> {
        if is_color_element(local) {
            return self.current.take();
        }
        None
    }
}

fn num(attrs: &str, key: &str) -> f64 {
    xml::attr(attrs, key)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .clamp(-10_000_000.0, 10_000_000.0)
}

fn hex(attrs: &str, key: &str) -> Option<u32> {
    let v = xml::attr(attrs, key)?;
    (v.len() == 6).then(|| u32::from_str_radix(&v, 16).ok()).flatten()
}

fn rgb(r: f64, g: f64, b: f64) -> u32 {
    let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (c(r) << 16) | (c(g) << 8) | c(b)
}

fn channels(c: u32) -> (f64, f64, f64) {
    let f = |s: u32| f64::from((c >> s) & 0xff) / 255.0;
    (f(16), f(8), f(0))
}

fn to_srgb(linear: f64) -> f64 {
    let l = linear.clamp(0.0, 1.0);
    if l <= 0.003_130_8 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

fn to_linear(s: f64) -> f64 {
    if s <= 0.040_45 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Les couleurs nommées les plus courantes (`<a:prstClr val="black"/>`).
fn preset(name: &str) -> Option<u32> {
    Some(match name {
        "black" => 0x000000,
        "white" => 0xffffff,
        "red" => 0xff0000,
        "green" => 0x008000,
        "blue" => 0x0000ff,
        "yellow" => 0xffff00,
        "gray" | "grey" => 0x808080,
        "darkGray" | "dkGray" => 0xa9a9a9,
        "lightGray" | "ltGray" => 0xd3d3d3,
        "orange" => 0xffa500,
        "purple" => 0x800080,
        _ => return None,
    })
}

fn to_hsl(c: u32) -> (f64, f64, f64) {
    let (r, g, b) = channels(c);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> u32 {
    if s == 0.0 {
        return rgb(l, l, l);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    rgb(hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0))
}

fn apply(mut c: u32, mods: &[(Adjust, f64)]) -> u32 {
    for &(m, v) in mods {
        c = match m {
            Adjust::LumMod | Adjust::LumOff | Adjust::SatMod | Adjust::SatOff => {
                let (h, s, l) = to_hsl(c);
                let (s, l) = match m {
                    Adjust::LumMod => (s, l * v),
                    Adjust::LumOff => (s, l + v),
                    Adjust::SatMod => (s * v, l),
                    _ => (s + v, l),
                };
                from_hsl(h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
            }
            // Comme PowerPoint : en valeurs linéaires.
            Adjust::Tint => {
                let (r, g, b) = channels(c);
                let t = |x: f64| to_srgb(1.0 - (1.0 - to_linear(x)) * v.clamp(0.0, 1.0));
                rgb(t(r), t(g), t(b))
            }
            Adjust::Shade => {
                let (r, g, b) = channels(c);
                let t = |x: f64| to_srgb(to_linear(x) * v.clamp(0.0, 1.0));
                rgb(t(r), t(g), t(b))
            }
        };
    }
    c
}

/// Une couleur ou un remplissage impossible à résoudre (image, motif,
/// couleur inconnue).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unresolved;

/// Un style de remplissage du thème (`<a:fillStyleLst>`, `<a:bgFillStyleLst>`).
#[derive(Debug, Clone, PartialEq)]
pub enum FillStyle {
    /// Uni : `phClr` (la couleur de la référence) ou une couleur fixe.
    Solid(ColorSpec),
    /// Dégradé : ses arrêts (souvent des variantes de `phClr`).
    Gradient(Vec<ColorSpec>),
    None,
    /// Image, motif : pas d'équivalent simple.
    Other,
}

/// Le thème d'une présentation : ses couleurs et ses styles de remplissage.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Theme {
    scheme: HashMap<String, u32>,
    pub fills: Vec<FillStyle>,
    pub bg_fills: Vec<FillStyle>,
}

impl Theme {
    pub fn parse(xml_text: &str) -> Theme {
        let mut theme = Theme::default();
        let mut path: Vec<String> = Vec::new();
        let mut reader = ColorReader::default();
        // Le style en cours de lecture : (liste, style).
        let mut style: Option<(bool, FillStyle)> = None;
        fn deliver(
            spec: ColorSpec,
            path: &[String],
            theme: &mut Theme,
            style: &mut Option<(bool, FillStyle)>,
        ) {
            let parent = path.last().map(String::as_str);
            if path.iter().any(|p| p == "clrScheme") {
                if let (Some(name), Base::Rgb(c)) = (parent, &spec.base) {
                    theme.scheme.insert(name.to_string(), *c);
                }
            } else if let Some((_, fill)) = style.as_mut() {
                match fill {
                    FillStyle::Solid(_) if parent == Some("solidFill") => *fill = FillStyle::Solid(spec),
                    FillStyle::Gradient(stops) if parent == Some("gs") => stops.push(spec),
                    _ => {}
                }
            }
        }
        for event in xml::Reader::new(xml_text) {
            match event {
                Event::Start { name, attrs, empty } => {
                    let local = local_name(name);
                    let parent = path.last().map(String::as_str);
                    let in_list = matches!(parent, Some("fillStyleLst" | "bgFillStyleLst"));
                    if in_list {
                        let fill = match local {
                            "solidFill" => FillStyle::Solid(ColorSpec {
                                base: Base::Scheme("phClr".into()),
                                mods: Vec::new(),
                            }),
                            "gradFill" => FillStyle::Gradient(Vec::new()),
                            "noFill" => FillStyle::None,
                            _ => FillStyle::Other,
                        };
                        let bg = parent == Some("bgFillStyleLst");
                        if empty {
                            if bg {
                                theme.bg_fills.push(fill);
                            } else {
                                theme.fills.push(fill);
                            }
                        } else {
                            style = Some((bg, fill));
                        }
                    }
                    if let Some(spec) = reader.start(local, attrs, empty) {
                        deliver(spec, &path, &mut theme, &mut style);
                    }
                    if !empty {
                        path.push(local.to_string());
                    }
                }
                Event::End { name } => {
                    let local = local_name(name);
                    path.pop();
                    if let Some(spec) = reader.end(local) {
                        deliver(spec, &path, &mut theme, &mut style);
                    }
                    if matches!(
                        path.last().map(String::as_str),
                        Some("fillStyleLst" | "bgFillStyleLst")
                    ) && let Some((bg, fill)) = style.take()
                    {
                        if bg {
                            theme.bg_fills.push(fill);
                        } else {
                            theme.fills.push(fill);
                        }
                    }
                }
                Event::Text(_) => {}
            }
        }
        theme
    }
}

/// La table de correspondance du masque : `bg1` → `lt1`, `tx1` → `dk1`…
#[derive(Debug, Clone, PartialEq)]
pub struct ColorMap(HashMap<String, String>);

impl Default for ColorMap {
    /// Celle de presque tous les masques : texte sombre sur fond clair.
    fn default() -> Self {
        let pairs = [("bg1", "lt1"), ("tx1", "dk1"), ("bg2", "lt2"), ("tx2", "dk2")];
        ColorMap(
            pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
        )
    }
}

impl ColorMap {
    /// Le premier `<p:clrMap>` ou `<a:overrideClrMapping>` de `xml_text`.
    pub fn find(xml_text: &str) -> Option<ColorMap> {
        xml::Reader::new(xml_text).find_map(|e| match e {
            Event::Start { name, attrs, .. }
                if matches!(local_name(name), "clrMap" | "overrideClrMapping") =>
            {
                let mut map = ColorMap::default();
                for key in [
                    "bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5",
                    "accent6", "hlink", "folHlink",
                ] {
                    if let Some(v) = xml::attr(attrs, key) {
                        map.0.insert(key.to_string(), v.into_owned());
                    }
                }
                Some(map)
            }
            _ => None,
        })
    }
}

/// Le thème et la table de correspondance : de quoi résoudre une couleur.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Palette {
    pub theme: Theme,
    pub map: ColorMap,
}

impl Palette {
    /// La couleur, ou `None` si on ne sait pas la résoudre. `ph` : la couleur
    /// de `phClr` (celle de la référence de style), s'il y en a une.
    pub fn resolve(&self, spec: &ColorSpec, ph: Option<u32>) -> Option<u32> {
        let base = match &spec.base {
            Base::Rgb(c) => *c,
            Base::Unknown => return None,
            Base::Scheme(name) if name == "phClr" => ph?,
            Base::Scheme(name) => {
                let target = self.map.0.get(name).map_or(name.as_str(), String::as_str);
                *self.theme.scheme.get(target)?
            }
        };
        Some(apply(base, &spec.mods))
    }

    /// Une couleur du thème par son nom (`tx1`, `bg1`, `accent1`…).
    pub fn scheme(&self, name: &str) -> Option<u32> {
        self.resolve(
            &ColorSpec {
                base: Base::Scheme(name.to_string()),
                mods: Vec::new(),
            },
            None,
        )
    }

    /// La couleur d'un style de remplissage (`fillRef idx`, `bgRef idx`), la
    /// référence ayant la couleur `ph`. Un dégradé donne la moyenne de ses
    /// arrêts. `Err` : impossible à dire (image, motif, couleur inconnue).
    pub fn fill(&self, style: &FillStyle, ph: Option<u32>) -> Result<Option<u32>, Unresolved> {
        match style {
            FillStyle::None => Ok(None),
            FillStyle::Other => Err(Unresolved),
            FillStyle::Solid(spec) => self.resolve(spec, ph).map(Some).ok_or(Unresolved),
            FillStyle::Gradient(stops) => {
                let colors: Option<Vec<u32>> = stops.iter().map(|s| self.resolve(s, ph)).collect();
                mean(&colors.ok_or(Unresolved)?).map(Some).ok_or(Unresolved)
            }
        }
    }
}

/// La couleur moyenne (pour un dégradé, dessiné uni).
pub fn mean(colors: &[u32]) -> Option<u32> {
    if colors.is_empty() {
        return None;
    }
    let n = colors.len() as f64;
    let sum = colors.iter().fold((0.0, 0.0, 0.0), |acc, &c| {
        let (r, g, b) = channels(c);
        (acc.0 + r, acc.1 + g, acc.2 + b)
    });
    Some(rgb(sum.0 / n, sum.1 / n, sum.2 / n))
}

/// Le rapport de contraste du WCAG entre deux couleurs (1 à 21).
pub fn contrast(a: u32, b: u32) -> f64 {
    let luminance = |c: u32| {
        let (r, g, b) = channels(c);
        0.2126 * to_linear(r) + 0.7152 * to_linear(g) + 0.0722 * to_linear(b)
    };
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEME: &str = r#"<a:theme xmlns:a="a"><a:themeElements>
      <a:clrScheme name="Office">
        <a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1>
        <a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1>
        <a:dk2><a:srgbClr val="44546A"/></a:dk2>
        <a:lt2><a:srgbClr val="E7E6E6"/></a:lt2>
        <a:accent1><a:srgbClr val="4472C4"/></a:accent1>
        <a:accent2><a:srgbClr val="ED7D31"/></a:accent2>
      </a:clrScheme>
      <a:fmtScheme name="Office">
        <a:fillStyleLst>
          <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
          <a:gradFill><a:gsLst>
            <a:gs pos="0"><a:schemeClr val="phClr"><a:lumMod val="110000"/></a:schemeClr></a:gs>
            <a:gs pos="100000"><a:schemeClr val="phClr"><a:shade val="98000"/></a:schemeClr></a:gs>
          </a:gsLst></a:gradFill>
          <a:blipFill><a:blip/></a:blipFill>
        </a:fillStyleLst>
        <a:bgFillStyleLst>
          <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
          <a:noFill/>
        </a:bgFillStyleLst>
      </a:fmtScheme></a:themeElements></a:theme>"#;

    fn read_one(fragment: &str) -> ColorSpec {
        let mut reader = ColorReader::default();
        for event in xml::Reader::new(fragment) {
            let done = match event {
                Event::Start { name, attrs, empty } => reader.start(local_name(name), attrs, empty),
                Event::End { name } => reader.end(local_name(name)),
                Event::Text(_) => None,
            };
            if let Some(spec) = done {
                return spec;
            }
        }
        panic!("pas de couleur dans {fragment}");
    }

    #[test]
    fn theme_et_correspondance() {
        let theme = Theme::parse(THEME);
        assert_eq!(theme.scheme.get("dk1"), Some(&0x000000));
        assert_eq!(theme.scheme.get("accent1"), Some(&0x4472c4));
        assert_eq!(theme.fills.len(), 3);
        assert!(matches!(theme.fills[1], FillStyle::Gradient(ref s) if s.len() == 2));
        assert_eq!(theme.fills[2], FillStyle::Other);
        assert_eq!(theme.bg_fills.len(), 2);
        assert_eq!(theme.bg_fills[1], FillStyle::None);

        let palette = Palette {
            theme,
            map: ColorMap::default(),
        };
        assert_eq!(palette.scheme("tx1"), Some(0x000000));
        assert_eq!(palette.scheme("bg1"), Some(0xffffff));
        assert_eq!(palette.scheme("accent6"), None, "absente du thème");
        // Un masque sombre inverse texte et fond.
        let dark = ColorMap::find(
            r#"<p:sldMaster><p:clrMap bg1="dk1" tx1="lt1" bg2="dk2" tx2="lt2"/></p:sldMaster>"#,
        )
        .unwrap();
        let palette = Palette { map: dark, ..palette };
        assert_eq!(palette.scheme("tx1"), Some(0xffffff));
        assert_eq!(palette.scheme("bg1"), Some(0x000000));
    }

    #[test]
    fn modificateurs() {
        let palette = Palette {
            theme: Theme::parse(THEME),
            map: ColorMap::default(),
        };
        // « Bleu, accentuation 1, plus sombre 25 % » de PowerPoint : 2F5597.
        let dark = read_one(r#"<a:schemeClr val="accent1"><a:lumMod val="75000"/></a:schemeClr>"#);
        assert_eq!(palette.resolve(&dark, None), Some(0x2f5597));
        // « plus clair 40 % » : lumMod 60 %, lumOff 40 % → 8FAADC.
        let light = read_one(
            r#"<a:schemeClr val="accent1"><a:lumMod val="60000"/><a:lumOff val="40000"/></a:schemeClr>"#,
        );
        // (à une unité d'arrondi près sur un canal)
        let l = palette.resolve(&light, None).unwrap();
        assert!(contrast(l, 0x8faadc) < 1.02, "{l:06x}");
        // Une couleur écrite en clair, une couleur nommée, une inconnue.
        assert_eq!(
            palette.resolve(&read_one(r#"<a:srgbClr val="C00000"/>"#), None),
            Some(0xc00000)
        );
        assert_eq!(
            palette.resolve(&read_one(r#"<a:prstClr val="white"/>"#), None),
            Some(0xffffff)
        );
        assert_eq!(
            palette.resolve(&read_one(r#"<a:prstClr val="papayaWhip"/>"#), None),
            None
        );
        // Teinte et ombre restent dans les bornes.
        let shade = read_one(r#"<a:srgbClr val="FFFFFF"><a:shade val="50000"/></a:srgbClr>"#);
        let s = palette.resolve(&shade, None).unwrap();
        assert!(s < 0xffffff && s > 0x808080, "{s:06x}");
        let tint = read_one(r#"<a:srgbClr val="000000"><a:tint val="50000"/></a:srgbClr>"#);
        let t = palette.resolve(&tint, None).unwrap();
        assert!(t > 0x808080, "{t:06x}");
        // phClr : la couleur de la référence.
        let ph = read_one(r#"<a:schemeClr val="phClr"/>"#);
        assert_eq!(palette.resolve(&ph, Some(0x123456)), Some(0x123456));
        assert_eq!(palette.resolve(&ph, None), None);
    }

    #[test]
    fn styles_de_remplissage() {
        let palette = Palette {
            theme: Theme::parse(THEME),
            map: ColorMap::default(),
        };
        let fills = palette.theme.fills.clone();
        assert_eq!(palette.fill(&fills[0], Some(0x4472c4)), Ok(Some(0x4472c4)));
        // Le dégradé : la moyenne de ses arrêts, proche de la couleur.
        let g = palette.fill(&fills[1], Some(0x4472c4)).unwrap().unwrap();
        assert!(contrast(g, 0x4472c4) < 1.2, "{g:06x}");
        assert_eq!(palette.fill(&fills[2], Some(0x4472c4)), Err(Unresolved));
        assert_eq!(palette.fill(&FillStyle::None, None), Ok(None));
    }

    #[test]
    fn contraste() {
        assert!((contrast(0x000000, 0xffffff) - 21.0).abs() < 0.01);
        assert!((contrast(0x777777, 0x777777) - 1.0).abs() < 0.01);
        assert!(contrast(0xffffff, 0xfffff0) < 1.1);
    }
}
