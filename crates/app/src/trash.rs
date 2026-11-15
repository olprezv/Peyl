//! La Corbeille dans l'explorateur (jalon 18) : la lister, restaurer, ou
//! ouvrir celle de Windows. La logique est dans `indexfiles_core::recycle` ;
//! ici, les vues pour l'interface et les commandes Tauri, groupées.
//!
//! Pas de « vider la Corbeille », pas de suppression définitive : règle du
//! projet. Voir `docs/jalon18.md`, section 5.

use std::path::Path;

use indexfiles_core::icons::IconKey;
use indexfiles_core::recycle::{self, Item, Restored};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BinItemView {
    /// À renvoyer à [`recycle_bin_restore`] : le chemin de la fiche `$I…`.
    pub id: String,
    pub name: String,
    /// Le chemin d'origine complet.
    pub original: String,
    /// Le dossier d'origine (« Emplacement d'origine »).
    pub folder: String,
    /// Date de suppression, millisecondes depuis 1970.
    pub deleted: f64,
    pub size: u64,
    pub dir: bool,
    pub ext: String,
    /// La clé de son icône de Windows, comme `EntryView::icon`.
    pub icon: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BinView {
    pub items: Vec<BinItemView>,
    /// Les lecteurs dont la Corbeille a été lue (`C:`, `D:`).
    pub drives: Vec<String>,
    /// Ce qui n'a pas pu être lu.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoredView {
    pub id: String,
    pub name: String,
    pub target: Option<String>,
    pub renamed: bool,
    pub recreated: bool,
    pub error: Option<String>,
}

fn item_view(item: &Item) -> BinItemView {
    let ext = if item.is_dir {
        String::new()
    } else {
        Path::new(&item.name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    BinItemView {
        id: item.id.clone(),
        name: item.name.clone(),
        original: item.original.display().to_string(),
        folder: item
            .original
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        deleted: item.deleted_ms as f64,
        size: item.size,
        dir: item.is_dir,
        ext,
        // Le `$R…` : il existe (un `.lnk` ou un `.exe` garde son icône propre).
        icon: IconKey::of(&item.data, item.is_dir).as_text(),
    }
}

fn restored_view(r: &Restored) -> RestoredView {
    RestoredView {
        id: r.id.clone(),
        name: r.name.clone(),
        target: r.target.as_ref().map(|t| t.display().to_string()),
        renamed: r.renamed,
        recreated: r.recreated,
        error: r.error.clone(),
    }
}

/// Le contenu de la Corbeille de l'utilisateur, tous lecteurs confondus.
#[tauri::command(async)]
pub fn recycle_bin_list() -> BinView {
    let listing = recycle::list();
    crate::trace(format_args!(
        "recycle_bin_list : {} élément(s), {} problème(s)",
        listing.items.len(),
        listing.problems.len()
    ));
    BinView {
        items: listing.items.iter().map(item_view).collect(),
        drives: listing
            .bins
            .iter()
            .filter_map(|b| b.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect(),
        problems: listing.problems,
    }
}

/// Restaure ces éléments à leur emplacement d'origine, sans jamais écraser.
#[tauri::command(async)]
pub fn recycle_bin_restore(ids: Vec<String>) -> Vec<RestoredView> {
    let report = recycle::restore(&ids);
    crate::trace(format_args!(
        "recycle_bin_restore {} élément(s) : {} échec(s)",
        ids.len(),
        report.iter().filter(|r| r.error.is_some()).count()
    ));
    report.iter().map(restored_view).collect()
}
