//! La Corbeille de Windows, lue et restaurée par IndexFiles (jalon 18).
//!
//! Depuis Windows Vista, la Corbeille n'est pas une base de données : chaque
//! lecteur a un dossier caché `X:\$Recycle.Bin`, et dedans un dossier par
//! utilisateur, nommé d'après son SID (`S-1-5-21-…-1001`). Un élément supprimé
//! y devient **deux** entrées de même suffixe :
//!
//! - `$R7ZO0P3.pdf` : le fichier (ou le dossier) lui-même, renommé ;
//! - `$I7ZO0P3.pdf` : une petite fiche, l'emplacement d'origine, la date de
//!   suppression et la taille (format décrit sur [`parse_info`]).
//!
//! **Restaurer**, c'est ce que fait l'Explorateur : renommer `$R…` en son
//! chemin d'origine (sur le même volume : un simple renommage, rien n'est
//! copié), puis retirer la fiche `$I…`, devenue sans objet. Ici, trois règles
//! en plus :
//!
//! 1. **Jamais d'écrasement.** Si le nom d'origine est repris, l'élément revient
//!    sous `rapport (2).pdf` (la règle des conflits du jalon 11), et le
//!    renommage lui-même refuse de remplacer (`MoveFileExW` sans
//!    `MOVEFILE_REPLACE_EXISTING`) : un fichier créé entre-temps est protégé
//!    par le système, pas par une vérification préalable.
//! 2. **Rien hors de la Corbeille.** Un élément à restaurer est désigné par
//!    son identifiant ([`Item::id`]), retrouvé dans une lecture **fraîche** des
//!    dossiers de la Corbeille : l'interface ne peut pas faire déplacer un
//!    fichier quelconque. Le chemin d'origine doit être sur le lecteur de la
//!    Corbeille qui le contient (jamais de copie entre volumes).
//! 3. **Rien de supprimé.** Pas de « vider la Corbeille », pas de suppression
//!    définitive : seule la fiche `$I…` d'un élément **déjà restauré** est
//!    retirée (sinon elle resterait orpheline, comme après une restauration
//!    par Windows).
//!
//! Le code ne lit que la Corbeille de l'utilisateur courant : son SID vient
//! du jeton du processus ([`crate::watch::win32::current_user_sid`]). Les
//! dossiers des autres comptes sont de toute façon interdits en lecture (sauf
//! en administrateur, d'où le SID plutôt qu'un essai de tous les dossiers).

use std::collections::HashSet;
use std::io;
use std::path::{Component, Path, PathBuf, Prefix};

use crate::browse::{move_no_replace, unique_child};

/// Écart entre l'origine des FILETIME (1601) et celle d'Unix (1970), en
/// centaines de nanosecondes.
const FILETIME_UNIX_EPOCH: i64 = 116_444_736_000_000_000;
/// Version 1 (Vista, 7, 8) : chemin de taille fixe, `MAX_PATH` caractères.
const V1_PATH_CHARS: usize = 260;
/// Au-delà, la fiche est jugée abîmée (les chemins longs de Windows plafonnent
/// à 32 767 caractères).
const MAX_PATH_CHARS: usize = 32_768;

/// Le contenu d'une fiche `$I…`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// 1 (Vista à 8) ou 2 (Windows 10 et 11).
    pub version: u64,
    /// Taille de l'élément au moment de la suppression (dossier : tout son
    /// contenu), en octets.
    pub size: u64,
    /// Date de suppression, en millisecondes depuis 1970 (UTC).
    pub deleted_ms: i64,
    /// Le chemin d'origine complet (`C:\Cours\rapport.pdf`).
    pub original: PathBuf,
}

/// Lit une fiche `$I…`. Deux formats, tous deux en petit-boutiste :
///
/// | Octets | Version 1 (Vista à 8)        | Version 2 (Windows 10, 11)              |
/// |--------|------------------------------|-----------------------------------------|
/// | 0..8   | `u64` version = 1            | `u64` version = 2                       |
/// | 8..16  | `i64` taille                 | `i64` taille                            |
/// | 16..24 | FILETIME de suppression      | FILETIME de suppression                 |
/// | 24..   | chemin UTF-16, 260 caractères, complété de zéros | `u32` longueur `n` en caractères (zéro final compris), puis `n` caractères UTF-16 |
///
/// Une fiche abîmée (trop courte, version inconnue, chemin vide ou relatif)
/// est refusée, jamais de panique.
pub fn parse_info(bytes: &[u8]) -> Result<Info, &'static str> {
    let u64_at = |at: usize| -> Option<u64> {
        bytes
            .get(at..at + 8)
            .map(|b| u64::from_le_bytes(b.try_into().expect("8 octets")))
    };
    let (Some(version), Some(size), Some(filetime)) = (u64_at(0), u64_at(8), u64_at(16)) else {
        return Err("fiche trop courte");
    };
    let path_units: &[u8] = match version {
        1 => bytes
            .get(24..24 + V1_PATH_CHARS * 2)
            .ok_or("fiche de version 1 trop courte")?,
        2 => {
            let n = bytes
                .get(24..28)
                .map(|b| u32::from_le_bytes(b.try_into().expect("4 octets")) as usize)
                .ok_or("fiche de version 2 trop courte")?;
            if n == 0 || n > MAX_PATH_CHARS {
                return Err("longueur de chemin invalide");
            }
            bytes.get(28..28 + n * 2).ok_or("chemin tronqué")?
        }
        _ => return Err("version de fiche inconnue"),
    };
    let units: Vec<u16> = path_units
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    if units.is_empty() {
        return Err("chemin d'origine vide");
    }
    let original = PathBuf::from(wide_to_os(&units));
    if !original.is_absolute() || original.file_name().is_none() {
        return Err("chemin d'origine invalide");
    }
    let filetime = filetime as i64;
    Ok(Info {
        version,
        // Une taille négative (jamais vue) ne veut rien dire : 0.
        size: i64::try_from(size).map_or(0, |s| s.max(0) as u64),
        deleted_ms: if filetime > FILETIME_UNIX_EPOCH {
            (filetime - FILETIME_UNIX_EPOCH) / 10_000
        } else {
            0
        },
        original,
    })
}

#[cfg(windows)]
fn wide_to_os(units: &[u16]) -> std::ffi::OsString {
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(units)
}

#[cfg(not(windows))]
fn wide_to_os(units: &[u16]) -> std::ffi::OsString {
    String::from_utf16_lossy(units).into()
}

/// Écrit une fiche `$I…` de version 2 (pour les tests, et la documentation
/// vivante du format).
pub fn encode_info_v2(size: u64, deleted_ms: i64, original: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&2u64.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&(deleted_ms * 10_000 + FILETIME_UNIX_EPOCH).to_le_bytes());
    let units: Vec<u16> = original.encode_utf16().chain(std::iter::once(0)).collect();
    out.extend_from_slice(&(units.len() as u32).to_le_bytes());
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

/// Un élément de la Corbeille.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// L'identifiant passé par l'interface : le chemin de la fiche `$I…`.
    pub id: String,
    /// La fiche `$I…`.
    pub info: PathBuf,
    /// L'élément lui-même, `$R…`.
    pub data: PathBuf,
    /// Le dossier de Corbeille qui le contient (`X:\$Recycle.Bin\<SID>`).
    pub bin: PathBuf,
    pub original: PathBuf,
    /// Le nom d'origine (`rapport.pdf`).
    pub name: String,
    pub deleted_ms: i64,
    pub size: u64,
    pub is_dir: bool,
}

/// Ce qu'on a pu lire de la Corbeille.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    /// Les plus récemment supprimés d'abord.
    pub items: Vec<Item>,
    /// Les dossiers de Corbeille lus.
    pub bins: Vec<PathBuf>,
    /// Ce qui n'a pas pu être lu (un dossier, une fiche abîmée), en français.
    pub problems: Vec<String>,
}

/// Lit un dossier de Corbeille (`X:\$Recycle.Bin\<SID>`). Une fiche `$I…`
/// sans son `$R…` (déjà restaurée ou vidée par Windows, fiche restée) est
/// ignorée sans bruit ; une fiche illisible est notée dans `problems`.
pub fn read_bin(bin: &Path, problems: &mut Vec<String>) -> io::Result<Vec<Item>> {
    let mut items = Vec::new();
    for entry in std::fs::read_dir(bin)? {
        let Ok(entry) = entry else { continue };
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else { continue };
        let Some(suffix) = name.strip_prefix("$I") else {
            continue;
        };
        if suffix.is_empty() {
            continue;
        }
        let info_path = entry.path();
        let data = bin.join(format!("$R{suffix}"));
        let Ok(meta) = std::fs::symlink_metadata(&data) else {
            continue;
        };
        let info = match read_small(&info_path)
            .map_err(|e| e.to_string())
            .and_then(|b| parse_info(&b).map_err(str::to_string))
        {
            Ok(info) => info,
            Err(why) => {
                problems.push(format!("{} : {why}", info_path.display()));
                continue;
            }
        };
        let display = info
            .original
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        items.push(Item {
            id: info_path.to_string_lossy().into_owned(),
            info: info_path,
            data,
            bin: bin.to_path_buf(),
            name: display,
            original: info.original,
            deleted_ms: info.deleted_ms,
            size: info.size,
            is_dir: meta.is_dir(),
        });
    }
    Ok(items)
}

/// Une fiche fait quelques centaines d'octets : au-delà de 128 Ko, ce n'en
/// est pas une (pas de lecture d'un gros fichier nommé `$I…` par hasard).
fn read_small(path: &Path) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(128 << 10)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Lit plusieurs dossiers de Corbeille (un par lecteur).
pub fn list_bins(bins: &[PathBuf]) -> Listing {
    let mut listing = Listing::default();
    for bin in bins {
        match read_bin(bin, &mut listing.problems) {
            Ok(items) => {
                listing.items.extend(items);
                listing.bins.push(bin.clone());
            }
            Err(e) => listing.problems.push(format!("{} : {e}", bin.display())),
        }
    }
    listing
        .items
        .sort_by(|a, b| b.deleted_ms.cmp(&a.deleted_ms).then_with(|| a.name.cmp(&b.name)));
    listing
}

/// Les dossiers de Corbeille de l'utilisateur courant : `X:\$Recycle.Bin\<SID>`
/// sur chaque disque fixe ou amovible présent qui en a un. Les lecteurs réseau
/// et les CD n'ont pas de Corbeille (et peuvent être lents à répondre).
#[cfg(windows)]
pub fn user_bins() -> Vec<PathBuf> {
    use crate::watch::win32;
    let Some(sid) = win32::current_user_sid() else {
        return Vec::new();
    };
    win32::logical_drives()
        .into_iter()
        .filter_map(|letter| {
            let root = PathBuf::from(format!("{letter}:\\"));
            match win32::drive_type(&root) {
                win32::DRIVE_FIXED => {}
                // Lecteur de cartes vide : pas de boîte « insérez un disque »
                // (`disk_space` la coupe) ; on ne va pas plus loin.
                win32::DRIVE_REMOVABLE if win32::disk_space(&root).is_some() => {}
                _ => return None,
            }
            let bin = root.join("$Recycle.Bin").join(&sid);
            bin.is_dir().then_some(bin)
        })
        .collect()
}

#[cfg(not(windows))]
pub fn user_bins() -> Vec<PathBuf> {
    Vec::new()
}

/// La Corbeille de l'utilisateur courant, sur tous ses lecteurs.
pub fn list() -> Listing {
    list_bins(&user_bins())
}

/// Ce qu'il est advenu d'un élément à restaurer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub id: String,
    /// Le nom d'origine (vide si l'élément est inconnu).
    pub name: String,
    pub original: Option<PathBuf>,
    /// Où l'élément est revenu.
    pub target: Option<PathBuf>,
    /// Le nom d'origine était pris : revenu sous `x (2)`.
    pub renamed: bool,
    /// Le dossier d'origine n'existait plus : recréé.
    pub recreated: bool,
    pub error: Option<String>,
}

/// Restaure les éléments `ids` de la Corbeille de l'utilisateur courant.
pub fn restore(ids: &[String]) -> Vec<Restored> {
    restore_in(&user_bins(), ids)
}

/// Restaure les éléments `ids`, cherchés dans une lecture fraîche de `bins`.
/// Chaque élément est indépendant : un échec n'empêche pas les suivants.
pub fn restore_in(bins: &[PathBuf], ids: &[String]) -> Vec<Restored> {
    let listing = list_bins(bins);
    let mut seen = HashSet::new();
    ids.iter()
        .filter(|id| seen.insert(id.as_str()))
        .map(|id| match listing.items.iter().find(|i| &i.id == id) {
            Some(item) => restore_one(item),
            None => Restored {
                id: id.clone(),
                name: String::new(),
                original: None,
                target: None,
                renamed: false,
                recreated: false,
                error: Some("n'est plus dans la Corbeille".into()),
            },
        })
        .collect()
}

fn restore_one(item: &Item) -> Restored {
    let mut report = Restored {
        id: item.id.clone(),
        name: item.name.clone(),
        original: Some(item.original.clone()),
        target: None,
        renamed: false,
        recreated: false,
        error: None,
    };
    match restore_item(item, &mut report) {
        Ok(target) => {
            // La fiche n'a plus d'objet. Si elle résiste (antivirus, droits),
            // l'élément est quand même restauré : une fiche sans `$R…` est
            // ignorée par la lecture, comme Windows le fait.
            let _ = std::fs::remove_file(&item.info);
            #[cfg(windows)]
            crate::watch::win32::notify_restored(&item.data, &target, item.is_dir, &item.bin);
            report.target = Some(target);
        }
        Err(why) => report.error = Some(why),
    }
    report
}

fn restore_item(item: &Item, report: &mut Restored) -> Result<PathBuf, String> {
    let original = &item.original;
    let (Some(parent), Some(name)) = (original.parent(), original.file_name()) else {
        return Err("emplacement d'origine invalide".into());
    };
    if original
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err("emplacement d'origine invalide".into());
    }
    // Jamais de copie entre volumes : l'élément revient sur son lecteur.
    match (volume_of(original), volume_of(&item.bin)) {
        (Some(a), Some(b)) if a == b => {}
        _ => {
            return Err(format!(
                "« {} » n'est pas sur le lecteur de cette Corbeille (lettre changée ?) : \
                 restaurer depuis la Corbeille de Windows",
                original.display()
            ));
        }
    }
    if std::fs::symlink_metadata(&item.data).is_err() {
        return Err("n'est plus dans la Corbeille".into());
    }
    match std::fs::metadata(parent) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "« {} » est un fichier, pas un dossier : rien n'a été déplacé",
                parent.display()
            ));
        }
        Err(_) => {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "dossier d'origine impossible à recréer ({}) : {e}",
                    parent.display()
                )
            })?;
            report.recreated = true;
        }
    }
    let name = name.to_string_lossy().into_owned();
    // Un autre programme prend le nom entre le choix et le renommage : le
    // renommage échoue (jamais d'écrasement), on en reprend un libre.
    for _ in 0..8 {
        let free = unique_child(parent, &name, item.is_dir);
        let target = parent.join(&free);
        match move_no_replace(&item.data, &target) {
            Ok(()) => {
                report.renamed = free != name;
                return Ok(target);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err("n'est plus dans la Corbeille".into());
            }
            Err(e) => return Err(format!("{e} : rien n'a été déplacé")),
        }
    }
    Err("aucun nom libre trouvé : rien n'a été déplacé".into())
}

/// Le volume d'un chemin, pour comparer : la lettre du lecteur sous Windows
/// (`C`), la racine ailleurs.
fn volume_of(path: &Path) -> Option<String> {
    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some((letter as char).to_ascii_uppercase().to_string())
            }
            _ => None,
        },
        Component::RootDir => Some("/".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("indexfiles-core-tests")
            .join("recycle")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Un faux `$Recycle.Bin\<SID>` : la fiche et l'élément, comme Windows.
    fn trash(bin: &Path, suffix: &str, original: &Path, content: Option<&str>, deleted_ms: i64) -> String {
        let info = bin.join(format!("$I{suffix}"));
        let size = content.map_or(0, |c| c.len() as u64);
        std::fs::write(
            &info,
            encode_info_v2(size, deleted_ms, &original.to_string_lossy()),
        )
        .unwrap();
        let data = bin.join(format!("$R{suffix}"));
        match content {
            Some(text) => std::fs::write(&data, text).unwrap(),
            None => {
                std::fs::create_dir_all(data.join("sous")).unwrap();
                std::fs::write(data.join("sous").join("a.txt"), "a").unwrap();
            }
        }
        info.to_string_lossy().into_owned()
    }

    // Fiches $I de la Corbeille de Windows (chemins d'origine Windows).
    #[cfg(windows)]
    #[test]
    fn fiche_version_2() {
        // Octets d'une vraie fiche de Windows 11 (chemin raccourci).
        let mut bytes = vec![2, 0, 0, 0, 0, 0, 0, 0];
        bytes.extend_from_slice(&0x5AD4_78D0u64.to_le_bytes());
        bytes.extend_from_slice(&[0x30, 0x6D, 0xC3, 0x50, 0x39, 0x72, 0xDD, 0x01]);
        let path: Vec<u16> = "C:\\Users\\moi\\a.txt\0".encode_utf16().collect();
        bytes.extend_from_slice(&(path.len() as u32).to_le_bytes());
        bytes.extend(path.iter().flat_map(|u| u.to_le_bytes()));
        let info = parse_info(&bytes).unwrap();
        assert_eq!(info.version, 2);
        assert_eq!(info.size, 0x5AD4_78D0);
        // 0x01DD7239_50C36D30 : un jour de 2026, en millisecondes Unix.
        assert_eq!(
            info.deleted_ms,
            (0x01DD_7239_50C3_6D30i64 - FILETIME_UNIX_EPOCH) / 10_000
        );
        assert!(info.deleted_ms > 1_700_000_000_000);
        assert_eq!(info.original, PathBuf::from("C:\\Users\\moi\\a.txt"));
        // Aller-retour par l'encodeur.
        let again = parse_info(&encode_info_v2(12, 1_000, "C:\\x\\é ü.pdf")).unwrap();
        assert_eq!((again.size, again.deleted_ms), (12, 1_000));
        assert_eq!(again.original, PathBuf::from("C:\\x\\é ü.pdf"));
    }

    // Fiches $I de la Corbeille de Windows (chemins d'origine Windows).
    #[cfg(windows)]
    #[test]
    fn fiche_version_1() {
        let mut bytes = vec![1, 0, 0, 0, 0, 0, 0, 0];
        bytes.extend_from_slice(&42u64.to_le_bytes());
        bytes.extend_from_slice(&(FILETIME_UNIX_EPOCH + 5_000 * 10_000).to_le_bytes());
        let mut path: Vec<u16> = "D:\\Cours\\TD 1.docx".encode_utf16().collect();
        path.resize(V1_PATH_CHARS, 0);
        bytes.extend(path.iter().flat_map(|u| u.to_le_bytes()));
        assert_eq!(bytes.len(), 544);
        let info = parse_info(&bytes).unwrap();
        assert_eq!((info.version, info.size, info.deleted_ms), (1, 42, 5_000));
        assert_eq!(info.original, PathBuf::from("D:\\Cours\\TD 1.docx"));
        assert!(parse_info(&bytes[..300]).is_err(), "version 1 tronquée");
    }

    // Fiches $I de la Corbeille de Windows (chemins d'origine Windows).
    #[cfg(windows)]
    #[test]
    fn fiches_abimees() {
        assert!(parse_info(&[]).is_err());
        assert!(parse_info(&[2, 0, 0]).is_err());
        let good = encode_info_v2(1, 1, "C:\\a\\b.txt");
        assert!(parse_info(&good[..good.len() - 4]).is_err(), "chemin tronqué");
        let mut unknown = good.clone();
        unknown[0] = 3;
        assert!(parse_info(&unknown).is_err(), "version inconnue");
        let mut huge = good.clone();
        huge[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_info(&huge).is_err(), "longueur absurde, sans panique");
        assert!(parse_info(&encode_info_v2(1, 1, "")).is_err(), "chemin vide");
        assert!(parse_info(&encode_info_v2(1, 1, "relatif.txt")).is_err());
        let mut negative = good;
        negative[8..16].copy_from_slice(&(-5i64).to_le_bytes());
        assert_eq!(parse_info(&negative).unwrap().size, 0);
    }

    #[test]
    fn lire_un_faux_dossier_de_corbeille() {
        let base = temp("lire");
        let bin = base.join("$Recycle.Bin").join("S-1-5-21-1");
        std::fs::create_dir_all(&bin).unwrap();
        let home = base.join("Cours");
        let a = trash(&bin, "AAAAAA.pdf", &home.join("rapport.pdf"), Some("pdf"), 2_000);
        trash(&bin, "BBBBBB", &home.join("TD"), None, 3_000);
        // Fiche orpheline (son `$R` a disparu) : ignorée ; fiche abîmée : notée.
        std::fs::write(bin.join("$ICCCCCC.txt"), encode_info_v2(1, 1, "C:\\x.txt")).unwrap();
        std::fs::write(bin.join("$IDDDDDD.txt"), b"abime").unwrap();
        std::fs::write(bin.join("$RDDDDDD.txt"), b"x").unwrap();
        std::fs::write(bin.join("desktop.ini"), b"[.ShellClassInfo]").unwrap();

        let listing = list_bins(&[bin.clone(), base.join("absent")]);
        assert_eq!(listing.items.len(), 2, "{listing:?}");
        // Les plus récents d'abord.
        assert_eq!(listing.items[0].name, "TD");
        assert!(listing.items[0].is_dir);
        let file = &listing.items[1];
        assert_eq!(
            (file.id.as_str(), file.name.as_str(), file.size),
            (a.as_str(), "rapport.pdf", 3)
        );
        assert_eq!(file.original, home.join("rapport.pdf"));
        assert_eq!(file.data, bin.join("$RAAAAAA.pdf"));
        assert!(!file.is_dir);
        assert_eq!(
            listing.problems.len(),
            2,
            "fiche abîmée et dossier absent : {listing:?}"
        );
        assert_eq!(listing.bins, vec![bin]);
    }

    #[test]
    fn restaurer_sans_ecraser() {
        let base = temp("restaurer");
        let bin = base.join("$Recycle.Bin").join("S-1-5-21-1");
        std::fs::create_dir_all(&bin).unwrap();
        let home = base.join("Cours");
        std::fs::create_dir_all(&home).unwrap();
        let free = trash(&bin, "AAAAAA.txt", &home.join("libre.txt"), Some("libre"), 1);
        let taken = trash(&bin, "BBBBBB.pdf", &home.join("rapport.pdf"), Some("ancien"), 2);
        std::fs::write(home.join("rapport.pdf"), "nouveau").unwrap();
        // Le dossier d'origine a disparu : recréé.
        let gone = trash(
            &bin,
            "CCCCCC",
            &home.join("Ancien").join("Projet").join("TD"),
            None,
            3,
        );

        let report = restore_in(
            std::slice::from_ref(&bin),
            &[free.clone(), taken.clone(), gone.clone(), free.clone()],
        );
        assert_eq!(
            report.len(),
            3,
            "un identifiant en double n'est traité qu'une fois"
        );
        assert!(report.iter().all(|r| r.error.is_none()), "{report:?}");

        assert_eq!(std::fs::read_to_string(home.join("libre.txt")).unwrap(), "libre");
        assert!(!report[0].renamed && !report[0].recreated);
        // Le fichier qui a pris la place est intact ; l'élément revient à côté.
        assert_eq!(
            std::fs::read_to_string(home.join("rapport.pdf")).unwrap(),
            "nouveau"
        );
        assert_eq!(
            std::fs::read_to_string(home.join("rapport (2).pdf")).unwrap(),
            "ancien"
        );
        assert!(report[1].renamed);
        assert_eq!(
            report[1].target.as_deref(),
            Some(home.join("rapport (2).pdf").as_path())
        );
        let td = home.join("Ancien").join("Projet").join("TD");
        assert!(td.join("sous").join("a.txt").is_file());
        assert!(report[2].recreated);
        // La Corbeille est vide : fiches et éléments sont partis.
        assert!(list_bins(std::slice::from_ref(&bin)).items.is_empty());
        assert_eq!(std::fs::read_dir(&bin).unwrap().count(), 0);

        // Une deuxième fois : plus rien à restaurer, rien ne bouge.
        let again = restore_in(std::slice::from_ref(&bin), &[free]);
        assert!(again[0].error.is_some());
        assert_eq!(std::fs::read_to_string(home.join("libre.txt")).unwrap(), "libre");
    }

    #[test]
    fn refus() {
        let base = temp("refus");
        let bin = base.join("$Recycle.Bin").join("S-1-5-21-1");
        std::fs::create_dir_all(&bin).unwrap();
        // Un identifiant qui n'est pas une fiche de la Corbeille : rien ne bouge.
        let outside = base.join("dehors.txt");
        std::fs::write(&outside, "x").unwrap();
        let report = restore_in(
            std::slice::from_ref(&bin),
            &[outside.to_string_lossy().into_owned()],
        );
        assert!(report[0].error.is_some() && outside.exists());

        // Le « dossier » d'origine est devenu un fichier : refusé, l'élément reste.
        std::fs::write(base.join("Cours"), "un fichier").unwrap();
        let id = trash(
            &bin,
            "AAAAAA.txt",
            &base.join("Cours").join("a.txt"),
            Some("a"),
            1,
        );
        let report = restore_in(std::slice::from_ref(&bin), std::slice::from_ref(&id));
        assert!(report[0].error.is_some(), "{report:?}");
        assert!(bin.join("$RAAAAAA.txt").is_file() && bin.join("$IAAAAAA.txt").is_file());

        // Chemin d'origine avec `..` : refusé.
        let id = trash(
            &bin,
            "BBBBBB.txt",
            &base.join("x").join("..").join("b.txt"),
            Some("b"),
            1,
        );
        let report = restore_in(std::slice::from_ref(&bin), &[id]);
        assert!(report[0].error.is_some());
        assert!(bin.join("$RBBBBBB.txt").is_file());
    }

    #[cfg(windows)]
    #[test]
    fn refus_d_un_autre_lecteur() {
        let base = temp("lecteur");
        let bin = base.join("$Recycle.Bin").join("S-1-5-21-1");
        std::fs::create_dir_all(&bin).unwrap();
        // La Corbeille est sur le lecteur du dossier temporaire ; l'origine
        // annoncée sur un autre : jamais de copie entre volumes.
        let here = volume_of(&bin).unwrap();
        let other = if here == "Q" { "R" } else { "Q" };
        let id = trash(
            &bin,
            "AAAAAA.txt",
            Path::new(&format!("{other}:\\a.txt")),
            Some("a"),
            1,
        );
        let report = restore_in(std::slice::from_ref(&bin), &[id]);
        assert!(
            report[0].error.as_deref().unwrap().contains("lecteur"),
            "{report:?}"
        );
        assert!(bin.join("$RAAAAAA.txt").is_file());
    }

    /// Lit la **vraie** Corbeille de l'utilisateur, sans rien changer. Pas
    /// lancé par défaut : `cargo test -p indexfiles-core recycle -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn lire_la_vraie_corbeille() {
        let bins = user_bins();
        assert!(!bins.is_empty(), "aucune Corbeille trouvée");
        let listing = list_bins(&bins);
        for item in &listing.items {
            println!(
                "{} | {} | {} o | {}",
                item.name,
                item.original.display(),
                item.size,
                item.deleted_ms
            );
        }
        println!("problèmes : {:?}", listing.problems);
    }
}
