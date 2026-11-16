//! Les graphiques d'Office (jalon 20), pour l'aperçu : DOCX, PPTX et XLSX
//! rangent chaque graphique dans une partie à lui (`charts/chart1.xml`, en
//! DrawingML Chart, préfixe `c:`).
//!
//! Le graphique y garde une **copie de ses données** (`<c:numCache>`,
//! `<c:strCache>`) à côté de la référence vers les cellules du classeur
//! (`Feuil1!$B$2:$B$5`) : on lit cette copie, sans jamais ouvrir le classeur
//! incorporé. C'est celle qu'Office affiche tant qu'on ne modifie pas les
//! données.
//!
//! # Ce qui est compris
//!
//! Un seul type par graphique : barres (horizontales ou verticales,
//! groupées, empilées, empilées à 100 %), courbes, aires, secteurs et
//! anneaux (`pieChart`, `pie3DChart`, `doughnutChart`). Les variantes 3D sont
//! dessinées à plat. Le titre, le nom de chaque série, les catégories (avec
//! leur format de nombre ou de date, voir [`super::numfmt`]), les valeurs, la
//! couleur de chaque série (et de chaque secteur) si elle est écrite, sinon
//! les couleurs d'accentuation du thème dans l'ordre.
//!
//! Ne sont pas montrés, mais comptés : les graphiques combinés (barres et
//! courbe ensemble), les nuages de points, radars, bulles, boursiers,
//! surfaces, et les nouveaux graphiques d'Office 2016 (`cx:`, cascade,
//! entonnoir…). Au plus [`MAX_SERIES`] séries de [`MAX_POINTS`] points.

use super::color::{ColorReader, Palette};
use super::numfmt;
use super::xml::{self, Event, local_name};

pub const MAX_SERIES: usize = 12;
pub const MAX_POINTS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    /// Barres horizontales.
    Bar,
    /// Barres verticales (histogramme).
    Column,
    Line,
    Area,
    Pie,
    Doughnut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Grouping {
    #[default]
    Clustered,
    Stacked,
    /// Empilé à 100 %.
    Percent,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Series {
    pub name: String,
    /// `None` : point absent.
    pub values: Vec<Option<f64>>,
    /// `0xRRGGBB`, ou `None` (l'interface choisit).
    pub color: Option<u32>,
    /// Secteurs : la couleur de chaque point, si elle est donnée.
    pub point_colors: Vec<Option<u32>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub kind: ChartKind,
    pub grouping: Grouping,
    pub title: Option<String>,
    pub categories: Vec<String>,
    pub series: Vec<Series>,
}

/// Le type d'un élément de `<c:plotArea>`, s'il en est un : `Some(None)`
/// pour un type qu'on ne dessine pas.
fn plot_kind(local: &str) -> Option<Option<ChartKind>> {
    Some(match local {
        "barChart" | "bar3DChart" => Some(ChartKind::Column),
        "lineChart" | "line3DChart" => Some(ChartKind::Line),
        "areaChart" | "area3DChart" => Some(ChartKind::Area),
        "pieChart" | "pie3DChart" | "ofPieChart" => Some(ChartKind::Pie),
        "doughnutChart" => Some(ChartKind::Doughnut),
        "scatterChart" | "radarChart" | "bubbleChart" | "stockChart" | "surfaceChart" | "surface3DChart" => {
            None
        }
        _ => return None,
    })
}

/// Lit un graphique ; `None` s'il n'est pas d'un type montré (voir l'en-tête)
/// ou n'a aucune série. `palette` : le thème du document, pour les couleurs.
pub fn parse(xml_text: &str, palette: Option<&Palette>) -> Option<Chart> {
    let mut path: Vec<String> = Vec::new();
    let mut kinds: Vec<Option<ChartKind>> = Vec::new();
    let mut grouping = Grouping::Clustered;
    let mut horizontal = false;
    let mut title: Option<String> = None;
    let mut title_seen = false;
    let mut title_deleted = false;
    let mut categories: Vec<String> = Vec::new();
    let mut series: Vec<Series> = Vec::new();
    let mut current: Option<Series> = None;
    // Catégories de la série en cours : (index, texte), et leur format.
    let mut cats: Vec<(usize, String)> = Vec::new();
    let mut cat_format: Option<String> = None;
    let mut point: Option<usize> = None;
    let mut dpt: Option<usize> = None;
    let mut text = String::new();
    let mut colors = ColorReader::default();
    // Sans thème, une couleur écrite en clair se résout quand même.
    let empty = Palette::default();
    let resolve = |spec| palette.unwrap_or(&empty).resolve(&spec, None);

    for event in xml::Reader::new(xml_text) {
        match event {
            Event::Start { name, attrs, empty } => {
                let local = local_name(name);
                let parent = path.last().map(String::as_str);
                let val = || xml::attr(attrs, "val").map(|v| v.into_owned());
                if parent == Some("plotArea")
                    && let Some(kind) = plot_kind(local)
                {
                    kinds.push(kind);
                }
                match local {
                    "barDir" => horizontal = val().as_deref() == Some("bar"),
                    "grouping" if parent.is_some_and(|p| p.ends_with("Chart")) => {
                        grouping = match val().as_deref() {
                            Some("stacked") => Grouping::Stacked,
                            Some("percentStacked") => Grouping::Percent,
                            _ => Grouping::Clustered,
                        }
                    }
                    "title" if parent == Some("chart") => title_seen = true,
                    "autoTitleDeleted" => {
                        title_deleted = val().as_deref().is_some_and(|v| v == "1" || v == "true")
                    }
                    "ser" if !empty => {
                        current = Some(Series::default());
                        cats.clear();
                    }
                    "pt" => point = xml::attr(attrs, "idx").and_then(|v| v.parse().ok()),
                    "idx" if parent == Some("dPt") => dpt = val().and_then(|v| v.parse().ok()),
                    "v" | "t" | "formatCode" if !empty => text.clear(),
                    _ => {}
                }
                if let Some(spec) = colors.start(local, attrs, empty) {
                    deliver(&path, resolve(spec), current.as_mut(), dpt);
                }
                if !empty {
                    path.push(local.to_string());
                }
            }
            Event::Text(t) => {
                if matches!(path.last().map(String::as_str), Some("v" | "t" | "formatCode")) {
                    text.push_str(&t);
                }
            }
            Event::End { name } => {
                let local = local_name(name);
                path.pop();
                if let Some(spec) = colors.end(local) {
                    deliver(&path, resolve(spec), current.as_mut(), dpt);
                }
                let inside = |name: &str| path.iter().any(|p| p == name);
                // Le titre du graphique, pas celui d'un axe.
                let chart_title = path.windows(2).any(|w| w[0] == "chart" && w[1] == "title");
                match local {
                    "t" if chart_title => {
                        let t = title.get_or_insert_with(String::new);
                        t.push_str(&text);
                    }
                    "p" if chart_title => {
                        if let Some(t) = title.as_mut()
                            && !t.is_empty()
                            && !t.ends_with(' ')
                        {
                            t.push(' ');
                        }
                    }
                    "formatCode" if inside("cat") => cat_format = Some(text.clone()),
                    "v" => {
                        let Some(s) = current.as_mut() else {
                            continue;
                        };
                        if inside("tx") {
                            s.name = text.trim().to_string();
                        } else if inside("cat") || inside("xVal") {
                            if let Some(i) = point.filter(|&i| i < MAX_POINTS) {
                                cats.push((i, text.trim().to_string()));
                            }
                        } else if (inside("val") || inside("yVal"))
                            && let Some(i) = point.filter(|&i| i < MAX_POINTS)
                        {
                            if s.values.len() <= i {
                                s.values.resize(i + 1, None);
                            }
                            s.values[i] = text.trim().parse::<f64>().ok().filter(|v| v.is_finite());
                        }
                    }
                    "dPt" => dpt = None,
                    "ser" => {
                        if let Some(s) = current.take()
                            && series.len() < MAX_SERIES
                        {
                            if categories.is_empty() && !cats.is_empty() {
                                let n = cats.iter().map(|(i, _)| i + 1).max().unwrap_or(0);
                                categories = vec![String::new(); n];
                                for (i, c) in cats.drain(..) {
                                    categories[i] = match (&cat_format, c.parse::<f64>()) {
                                        (Some(code), Ok(v)) => numfmt::format(v, code, false).unwrap_or(c),
                                        _ => c,
                                    };
                                }
                            }
                            series.push(s);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    // Un seul type, montré.
    let &[Some(mut kind)] = kinds.as_slice() else {
        return None;
    };
    if kind == ChartKind::Column && horizontal {
        kind = ChartKind::Bar;
    }
    if series.is_empty() {
        return None;
    }
    // Toutes les séries ont autant de points que de catégories.
    let n = series
        .iter()
        .map(|s| s.values.len())
        .max()
        .unwrap_or(0)
        .max(categories.len())
        .min(MAX_POINTS);
    categories.resize(n, String::new());
    for (i, s) in series.iter_mut().enumerate() {
        s.values.resize(n, None);
        s.point_colors.resize(
            if matches!(kind, ChartKind::Pie | ChartKind::Doughnut) {
                n
            } else {
                0
            },
            None,
        );
        if s.color.is_none() {
            // Les couleurs d'accentuation du thème, dans l'ordre (style par défaut).
            s.color = palette.and_then(|p| p.scheme(&format!("accent{}", i % 6 + 1)));
        }
        if matches!(kind, ChartKind::Pie | ChartKind::Doughnut) {
            for (j, c) in s.point_colors.iter_mut().enumerate() {
                if c.is_none() {
                    *c = palette.and_then(|p| p.scheme(&format!("accent{}", j % 6 + 1)));
                }
            }
        }
    }
    let title = if title_deleted {
        None
    } else {
        title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            // Titre automatique : le nom de la seule série.
            .or_else(|| (title_seen && series.len() == 1).then(|| series[0].name.clone()))
            .filter(|t| !t.is_empty())
    };
    Some(Chart {
        kind,
        grouping,
        title,
        categories,
        series,
    })
}

/// Une couleur de série (`<c:ser><c:spPr><a:solidFill>`) ou d'un point
/// (`<c:dPt>`) ; les autres (axes, quadrillage, texte) sont ignorées.
fn deliver(path: &[String], color: Option<u32>, series: Option<&mut Series>, dpt: Option<usize>) {
    let (Some(s), Some(color)) = (series, color) else {
        return;
    };
    let n = path.len();
    if n < 3 || path[n - 1] != "solidFill" || path[n - 2] != "spPr" {
        return;
    }
    match (path[n - 3].as_str(), dpt) {
        ("ser", _) => s.color = Some(color),
        ("dPt", Some(i)) if i < MAX_POINTS => {
            if s.point_colors.len() <= i {
                s.point_colors.resize(i + 1, None);
            }
            s.point_colors[i] = Some(color);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::color::{ColorMap, Theme};

    fn palette() -> Palette {
        Palette {
            theme: Theme::parse(
                r#"<a:theme xmlns:a="a"><a:clrScheme>
                <a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
                <a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2>
                <a:accent3><a:srgbClr val="A5A5A5"/></a:accent3></a:clrScheme></a:theme>"#,
            ),
            map: ColorMap::default(),
        }
    }

    fn ser(name: &str, cats: &[&str], vals: &[&str], extra: &str) -> String {
        let pts = |v: &[&str]| -> String {
            v.iter()
                .enumerate()
                .map(|(i, x)| format!(r#"<c:pt idx="{i}"><c:v>{x}</c:v></c:pt>"#))
                .collect()
        };
        format!(
            r#"<c:ser><c:idx val="0"/><c:tx><c:strRef><c:f>F!$B$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>{name}</c:v></c:pt></c:strCache></c:strRef></c:tx>{extra}
            <c:cat><c:strRef><c:strCache><c:ptCount val="{}"/>{}</c:strCache></c:strRef></c:cat>
            <c:val><c:numRef><c:f>F!$B$2:$B$4</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>{}</c:numCache></c:numRef></c:val></c:ser>"#,
            cats.len(),
            pts(cats),
            vals.len(),
            pts(vals)
        )
    }

    fn chart(plot: &str, title: &str) -> String {
        format!(
            r#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart>{title}<c:autoTitleDeleted val="0"/><c:plotArea><c:layout/>{plot}
            <c:catAx><c:axId val="1"/><c:spPr><a:ln><a:solidFill><a:srgbClr val="D9D9D9"/></a:solidFill></a:ln></c:spPr></c:catAx></c:plotArea></c:chart></c:chartSpace>"#
        )
    }

    #[test]
    fn histogramme_groupe() {
        let plot = format!(
            r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>{}{}</c:barChart>"#,
            ser("Rendement", &["TP1", "TP2", "TP3"], &["0.31", "0.35", ""], ""),
            ser(
                "Pertes",
                &["TP1", "TP2", "TP3"],
                &["12", "9.5", "7"],
                r#"<c:spPr><a:solidFill><a:srgbClr val="C00000"/></a:solidFill><a:ln><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:ln></c:spPr>"#
            ),
        );
        let title = r#"<c:title><c:tx><c:rich><a:p><a:r><a:t>Bilan des </a:t></a:r><a:r><a:t>TP</a:t></a:r></a:p></c:rich></c:tx></c:title>"#;
        let c = parse(&chart(&plot, title), Some(&palette())).unwrap();
        assert_eq!(c.kind, ChartKind::Column);
        assert_eq!(c.grouping, Grouping::Clustered);
        assert_eq!(c.title.as_deref(), Some("Bilan des TP"));
        assert_eq!(c.categories, ["TP1", "TP2", "TP3"]);
        assert_eq!(c.series.len(), 2);
        assert_eq!(c.series[0].name, "Rendement");
        assert_eq!(c.series[0].values, [Some(0.31), Some(0.35), None]);
        assert_eq!(c.series[0].color, Some(0x4472c4), "accent1 par défaut");
        assert_eq!(c.series[1].color, Some(0xc00000), "remplissage, pas le contour");
        assert!(c.series[0].point_colors.is_empty());
    }

    #[test]
    fn barres_secteurs_et_refus() {
        let bar = format!(
            r#"<c:barChart><c:barDir val="bar"/><c:grouping val="percentStacked"/>{}</c:barChart>"#,
            ser("A", &["x"], &["1"], "")
        );
        let c = parse(&chart(&bar, ""), None).unwrap();
        assert_eq!((c.kind, c.grouping), (ChartKind::Bar, Grouping::Percent));
        assert_eq!(c.series[0].color, None, "sans thème");
        assert_eq!(c.title, None);

        // Secteurs : titre automatique (la seule série), couleur d'un point.
        let pie = format!(
            r#"<c:pieChart><c:varyColors val="1"/>{}</c:pieChart>"#,
            ser(
                "Répartition",
                &["Cours", "TD", "TP"],
                &["10", "20", "30"],
                r#"<c:dPt><c:idx val="1"/><c:spPr><a:solidFill><a:srgbClr val="00B050"/></a:solidFill></c:spPr></c:dPt>"#
            )
        );
        let c = parse(&chart(&pie, "<c:title/>"), Some(&palette())).unwrap();
        assert_eq!(c.kind, ChartKind::Pie);
        assert_eq!(c.title.as_deref(), Some("Répartition"));
        assert_eq!(
            c.series[0].point_colors,
            [Some(0x4472c4), Some(0x00b050), Some(0xa5a5a5)]
        );

        // Dates en catégories : le format de nombre est appliqué.
        let line = r#"<c:lineChart><c:grouping val="standard"/><c:ser><c:cat><c:numRef><c:numCache><c:formatCode>dd/mm/yyyy</c:formatCode><c:pt idx="0"><c:v>45231</c:v></c:pt></c:numCache></c:numRef></c:cat><c:val><c:numRef><c:numCache><c:pt idx="0"><c:v>3</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:lineChart>"#;
        let c = parse(&chart(line, ""), None).unwrap();
        assert_eq!(c.kind, ChartKind::Line);
        assert_eq!(c.categories, ["01/11/2023"]);

        // Combiné, nuage de points, vide : non montrés.
        let combo = format!("{bar}<c:lineChart>{}</c:lineChart>", ser("B", &["x"], &["2"], ""));
        assert!(parse(&chart(&combo, ""), None).is_none());
        let scatter = format!(
            "<c:scatterChart>{}</c:scatterChart>",
            ser("S", &["1"], &["2"], "")
        );
        assert!(parse(&chart(&scatter, ""), None).is_none());
        assert!(parse(&chart("<c:barChart/>", ""), None).is_none());
        assert!(parse("pas du xml <<<", None).is_none());
    }
}
