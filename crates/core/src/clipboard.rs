//! Le presse-papiers de Windows pour les fichiers (jalon 18).
//!
//! Copier ou couper des fichiers dans l'Explorateur de Windows dépose dans le
//! presse-papiers deux formats, que ce module sait écrire et lire :
//!
//! - **`CF_HDROP`** (format n° 15) : une structure `DROPFILES` de 20 octets,
//!   suivie des chemins complets en UTF-16, chacun terminé par un zéro, et
//!   d'un zéro de plus pour finir la liste ([`encode_dropfiles`],
//!   [`decode_dropfiles`]) ;
//! - **`Preferred DropEffect`** (format enregistré par son nom) : un `DWORD`,
//!   `DROPEFFECT_COPY` (1) pour Copier, `DROPEFFECT_MOVE` (2) pour Couper
//!   ([`encode_drop_effect`], [`decode_drop_effect`]).
//!
//! L'encodage et le décodage sont du code sûr, testé sur des octets : les
//! tests ne touchent jamais au vrai presse-papiers. Les appels à Windows
//! (`OpenClipboard`, `SetClipboardData`…) sont dans `watch/win32.rs`, le seul
//! fichier du projet qui contient du code `unsafe` ; les fonctions publiques
//! en bas de ce module ([`write_files`], [`read_files`]…) les enveloppent.

use std::io;
use std::path::{Path, PathBuf};

use crate::transfer::Mode;

/// Taille de l'en-tête `DROPFILES` : `pFiles` (`DWORD`), `pt` (`POINT`, deux
/// `LONG`), `fNC` (`BOOL`), `fWide` (`BOOL`).
pub const DROPFILES_HEADER: usize = 20;

/// `DROPEFFECT_COPY` et `DROPEFFECT_MOVE` (`oleidl.h`).
pub const DROPEFFECT_COPY: u32 = 1;
pub const DROPEFFECT_MOVE: u32 = 2;

/// Le nom du format qui dit « copier » ou « couper » (`CFSTR_PREFERREDDROPEFFECT`).
pub const PREFERRED_DROP_EFFECT: &str = "Preferred DropEffect";

/// Ce que le presse-papiers de Windows contient en fait de fichiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardFiles {
    pub paths: Vec<PathBuf>,
    /// `Move` si les fichiers ont été coupés.
    pub mode: Mode,
}

/// Le chemin tel que l'Explorateur l'attend : sans la forme verbatim
/// (`\\?\C:\…` → `C:\…`, `\\?\UNC\serveur\…` → `\\serveur\…`).
fn plain(path: &Path) -> Vec<u16> {
    let wide = to_wide(path);
    let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
    let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
    if wide.starts_with(&unc) {
        let mut out: Vec<u16> = r"\\".encode_utf16().collect();
        out.extend_from_slice(&wide[unc.len()..]);
        out
    } else if wide.starts_with(&prefix) {
        wide[prefix.len()..].to_vec()
    } else {
        wide
    }
}

#[cfg(windows)]
fn to_wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().collect()
}

#[cfg(not(windows))]
fn to_wide(path: &Path) -> Vec<u16> {
    path.to_string_lossy().encode_utf16().collect()
}

#[cfg(windows)]
fn from_wide(wide: &[u16]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_wide(wide))
}

#[cfg(not(windows))]
fn from_wide(wide: &[u16]) -> PathBuf {
    PathBuf::from(String::from_utf16_lossy(wide))
}

/// Le contenu d'un `CF_HDROP` : en-tête `DROPFILES` (`pFiles` = 20, point
/// nul, `fNC` = 0, `fWide` = 1), puis les chemins en UTF-16 petit-boutiste,
/// chacun suivi d'un zéro, puis un zéro final. Un chemin vide est sauté (il
/// finirait la liste avant l'heure).
pub fn encode_dropfiles(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DROPFILES_HEADER + paths.len() * 64);
    out.extend_from_slice(&(DROPFILES_HEADER as u32).to_le_bytes()); // pFiles
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    out.extend_from_slice(&0i32.to_le_bytes()); // fNC
    out.extend_from_slice(&1i32.to_le_bytes()); // fWide : UTF-16
    for path in paths {
        // Un zéro au milieu d'un chemin couperait la liste : il ne peut pas
        // venir d'un vrai chemin Windows, on l'écarte.
        let wide: Vec<u16> = plain(path).into_iter().filter(|&c| c != 0).collect();
        if wide.is_empty() {
            continue;
        }
        for c in wide {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    }
    out.extend_from_slice(&[0, 0]);
    out
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Les chemins d'un `CF_HDROP`. Ne panique jamais : en-tête trop court ou
/// `pFiles` hors des octets → `None` ; liste sans zéro final (bloc tronqué)
/// → les chemins complets lus jusque-là. `fWide` = 0 (forme ANSI, rare) :
/// décodé en Windows-1252.
pub fn decode_dropfiles(bytes: &[u8]) -> Option<Vec<PathBuf>> {
    let offset = u32_at(bytes, 0)? as usize;
    let wide = u32_at(bytes, 16)? != 0;
    if bytes.len() < DROPFILES_HEADER || offset < DROPFILES_HEADER || offset > bytes.len() {
        return None;
    }
    let list = &bytes[offset..];
    let mut paths = Vec::new();
    if wide {
        let units: Vec<u16> = list
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let mut rest = &units[..];
        while let Some(end) = rest.iter().position(|&c| c == 0) {
            if end == 0 {
                break; // le double zéro : fin de la liste
            }
            paths.push(from_wide(&rest[..end]));
            rest = &rest[end + 1..];
        }
    } else {
        let mut rest = list;
        while let Some(end) = rest.iter().position(|&c| c == 0) {
            if end == 0 {
                break;
            }
            let (text, _, _) = encoding_rs::WINDOWS_1252.decode(&rest[..end]);
            paths.push(PathBuf::from(text.into_owned()));
            rest = &rest[end + 1..];
        }
    }
    Some(paths)
}

/// Le `DWORD` de `Preferred DropEffect`.
pub fn encode_drop_effect(mode: Mode) -> [u8; 4] {
    match mode {
        Mode::Copy => DROPEFFECT_COPY,
        Mode::Move => DROPEFFECT_MOVE,
    }
    .to_le_bytes()
}

/// Copier ou déplacer, d'après `Preferred DropEffect`. L'Explorateur écrit 5
/// (copier | lien) pour Copier et 2 pour Couper : on regarde le bit
/// « déplacer » seul quand « copier » n'y est pas. Format absent ou illisible
/// → copier (le plus prudent : rien ne disparaît de la source).
pub fn decode_drop_effect(bytes: Option<&[u8]>) -> Mode {
    match bytes.and_then(|b| u32_at(b, 0)) {
        Some(effect) if effect & DROPEFFECT_MOVE != 0 && effect & DROPEFFECT_COPY == 0 => Mode::Move,
        _ => Mode::Copy,
    }
}

// ---------------------------------------------------------------------------
// Le vrai presse-papiers (Windows seulement). Jamais appelé par les tests.
// ---------------------------------------------------------------------------

/// Le numéro de version du presse-papiers (`GetClipboardSequenceNumber`) :
/// il change à chaque écriture, par n'importe quel programme. Sans ouvrir le
/// presse-papiers. 0 hors de Windows.
pub fn sequence() -> u32 {
    #[cfg(windows)]
    {
        crate::watch::win32::clipboard_sequence()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Le presse-papiers contient-il des fichiers (`CF_HDROP`) ? Sans l'ouvrir.
pub fn has_files() -> bool {
    #[cfg(windows)]
    {
        crate::watch::win32::clipboard_has_files()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Remplace le contenu du presse-papiers par ces fichiers, à copier ou à
/// déplacer. `owner` : la fenêtre (`HWND`) propriétaire, ou `None`. Rend le
/// numéro de version qui suit l'écriture.
pub fn write_files(owner: Option<isize>, paths: &[PathBuf], mode: Mode) -> io::Result<u32> {
    if paths.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "aucun fichier à copier",
        ));
    }
    #[cfg(windows)]
    {
        let drop = encode_dropfiles(paths);
        let effect = encode_drop_effect(mode);
        crate::watch::win32::clipboard_write_files(owner, &drop, &effect)
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, mode);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "presse-papiers géré sous Windows seulement",
        ))
    }
}

/// Les fichiers du presse-papiers, avec le numéro de version au moment de la
/// lecture. `None` : pas de fichiers (du texte, une image, rien).
pub fn read_files() -> io::Result<(u32, Option<ClipboardFiles>)> {
    #[cfg(windows)]
    {
        let (seq, raw) = crate::watch::win32::clipboard_read_files()?;
        let files = raw.and_then(|(drop, effect)| {
            let paths = decode_dropfiles(&drop)?;
            (!paths.is_empty()).then(|| ClipboardFiles {
                paths,
                mode: decode_drop_effect(effect.as_deref()),
            })
        });
        Ok((seq, files))
    }
    #[cfg(not(windows))]
    {
        Ok((0, None))
    }
}

/// Vide le presse-papiers, **seulement** si personne n'y a écrit depuis la
/// version `seq` (après avoir collé des fichiers coupés, comme Windows).
/// Rend `true` s'il a été vidé.
pub fn clear_if(seq: u32) -> io::Result<bool> {
    #[cfg(windows)]
    {
        crate::watch::win32::clipboard_clear_if(seq)
    }
    #[cfg(not(windows))]
    {
        let _ = seq;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide_bytes(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn en_tete_dropfiles() {
        let bytes = encode_dropfiles(&[PathBuf::from(r"C:\a.txt")]);
        assert_eq!(&bytes[0..4], &20u32.to_le_bytes(), "pFiles");
        assert_eq!(&bytes[4..16], &[0u8; 12], "pt et fNC");
        assert_eq!(&bytes[16..20], &1u32.to_le_bytes(), "fWide");
    }

    #[test]
    fn chemins_separes_par_des_zeros_et_double_zero_final() {
        let bytes = encode_dropfiles(&[PathBuf::from(r"C:\a"), PathBuf::from(r"D:\été")]);
        let mut expected = wide_bytes(r"C:\a");
        expected.extend_from_slice(&[0, 0]);
        expected.extend(wide_bytes(r"D:\été"));
        expected.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(&bytes[20..], &expected[..]);
    }

    #[test]
    fn liste_vide_un_seul_zero_final() {
        let bytes = encode_dropfiles(&[]);
        assert_eq!(bytes.len(), 22);
        assert_eq!(decode_dropfiles(&bytes), Some(vec![]));
    }

    #[test]
    fn aller_retour() {
        let paths = vec![
            PathBuf::from(r"C:\Cours\Thermo\cycle de Carnot.pdf"),
            PathBuf::from(r"D:\Notes\ça — 😀.md"),
            PathBuf::from(r"\\serveur\partage\x"),
        ];
        assert_eq!(decode_dropfiles(&encode_dropfiles(&paths)), Some(paths));
    }

    #[test]
    fn forme_verbatim_retiree() {
        let bytes = encode_dropfiles(&[PathBuf::from(r"\\?\C:\long\x"), PathBuf::from(r"\\?\UNC\srv\p\y")]);
        assert_eq!(
            decode_dropfiles(&bytes),
            Some(vec![PathBuf::from(r"C:\long\x"), PathBuf::from(r"\\srv\p\y")])
        );
    }

    #[test]
    fn chemin_vide_saute() {
        let bytes = encode_dropfiles(&[PathBuf::new(), PathBuf::from(r"C:\b")]);
        assert_eq!(decode_dropfiles(&bytes), Some(vec![PathBuf::from(r"C:\b")]));
    }

    #[test]
    fn decalage_pfiles_respecte() {
        // Un autre programme peut placer la liste plus loin (en-tête plus long).
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&24u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0xAA; 4]);
        bytes.extend(wide_bytes(r"C:\x"));
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(decode_dropfiles(&bytes), Some(vec![PathBuf::from(r"C:\x")]));
    }

    #[test]
    fn octets_invalides_sans_panique() {
        assert_eq!(decode_dropfiles(&[]), None);
        assert_eq!(decode_dropfiles(&[20, 0, 0]), None);
        // pFiles plus petit que l'en-tête, ou au-delà des octets.
        let mut bad = encode_dropfiles(&[PathBuf::from(r"C:\a")]);
        bad[0] = 4;
        assert_eq!(decode_dropfiles(&bad), None);
        bad[0..4].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(decode_dropfiles(&bad), None);
        // Tronqué : pas de zéro final, octet impair.
        let mut cut = encode_dropfiles(&[PathBuf::from(r"C:\a"), PathBuf::from(r"C:\bbb")]);
        cut.truncate(cut.len() - 5);
        assert_eq!(decode_dropfiles(&cut), Some(vec![PathBuf::from(r"C:\a")]));
        // Au hasard.
        for n in 0..64u8 {
            let junk: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37).wrapping_add(n)).collect();
            let _ = decode_dropfiles(&junk);
        }
    }

    #[test]
    fn forme_ansi_en_windows_1252() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&20u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&0u32.to_le_bytes()); // fWide = 0
        bytes.extend_from_slice(b"C:\\caf\xe9.txt\0D:\\b\0\0");
        assert_eq!(
            decode_dropfiles(&bytes),
            Some(vec![PathBuf::from(r"C:\café.txt"), PathBuf::from(r"D:\b")])
        );
    }

    #[test]
    fn effet_prefere() {
        assert_eq!(encode_drop_effect(Mode::Copy), 1u32.to_le_bytes());
        assert_eq!(encode_drop_effect(Mode::Move), 2u32.to_le_bytes());
        assert_eq!(decode_drop_effect(Some(&2u32.to_le_bytes())), Mode::Move);
        assert_eq!(decode_drop_effect(Some(&1u32.to_le_bytes())), Mode::Copy);
        // L'Explorateur : 5 = copier | lien.
        assert_eq!(decode_drop_effect(Some(&5u32.to_le_bytes())), Mode::Copy);
        // Copier et déplacer à la fois : copier, le plus prudent.
        assert_eq!(decode_drop_effect(Some(&3u32.to_le_bytes())), Mode::Copy);
        assert_eq!(decode_drop_effect(None), Mode::Copy);
        assert_eq!(decode_drop_effect(Some(&[2, 0])), Mode::Copy);
        // Plus long qu'un DWORD (certains programmes) : les 4 premiers octets.
        assert_eq!(decode_drop_effect(Some(&[2, 0, 0, 0, 9, 9, 9, 9])), Mode::Move);
    }

    /// Le vrai presse-papiers : **jamais lancé par défaut** (il est à
    /// l'utilisateur). `cargo test -p indexfiles-core -- --ignored clipboard`
    /// remplace son contenu.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn vrai_presse_papiers() {
        let paths = vec![PathBuf::from(r"C:\Windows\notepad.exe")];
        let seq = write_files(None, &paths, Mode::Move).unwrap();
        let (now, files) = read_files().unwrap();
        assert_eq!(now, seq);
        assert_eq!(
            files,
            Some(ClipboardFiles {
                paths,
                mode: Mode::Move
            })
        );
        assert!(has_files());
        assert!(clear_if(seq).unwrap());
        assert!(!has_files());
    }
}
