//! Appels à l'API Windows, écrits à la main (jalon 5).
//!
//! C'est **le seul module du projet qui contient du code `unsafe`** : la
//! crate est compilée avec `#![deny(unsafe_code)]`, et seul ce fichier en est
//! exempté. Chaque bloc `unsafe` porte un commentaire `SAFETY` qui dit
//! pourquoi l'appel est correct.
//!
//! Les fonctions sont déclarées ci-dessous avec les types exacts de la
//! documentation Microsoft (`HANDLE` = pointeur, `DWORD` = `u32`,
//! `BOOL` = `i32`, `WORD` = `u16`, `HRESULT` = `i32`) :
//!
//! | Fonction                 | Rôle                                                  |
//! |--------------------------|-------------------------------------------------------|
//! | `CreateFileW`            | ouvrir le dossier surveillé (un « handle »)           |
//! | `ReadDirectoryChangesW`  | attendre les changements, bloquant                    |
//! | `CancelSynchronousIo`    | débloquer cette attente depuis un autre thread        |
//! | `GetCurrentProcess`      | le processus courant (pseudo-handle)                  |
//! | `SetPriorityClass`       | passer en priorité basse                              |
//! | `GetCurrentThread`       | le thread courant (pseudo-handle, jalon 6)            |
//! | `SetThreadPriority`      | un seul thread en arrière-plan : CPU et disque (jalon 6) |
//! | `K32GetProcessMemoryInfo`| mémoire du processus, pour le banc d'essai (jalon 7)  |
//! | `GetLogicalDrives`       | les lettres de lecteur présentes (jalon 10)           |
//! | `GetDriveTypeW`          | fixe, amovible, réseau, CD… (jalon 10)                |
//! | `GetDiskFreeSpaceExW`    | place libre et totale (jalon 10)                      |
//! | `GetVolumeInformationW`  | nom du volume (jalon 10)                              |
//! | `SetThreadErrorMode`     | pas de boîte « insérez un disque » (jalon 10)         |
//! | `SHFileOperationW`       | `shell32` : envoyer à la Corbeille (jalon 10)         |
//! | `SHGetKnownFolderPath`   | `shell32` : Bureau, Documents, Téléchargements (jalon 10) |
//! | `CoTaskMemFree`          | `ole32` : libérer le chemin rendu par la précédente   |
//!
//! Le handle est rangé dans un `OwnedHandle` de la bibliothèque standard,
//! qui le ferme tout seul (`CloseHandle`) : pas de fuite, même en cas
//! d'erreur. Le décodage des notifications, lui, est du code sûr (voir
//! `super::parse_notifications`).

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::Path;
use std::ptr::null_mut;

type Handle = *mut c_void;

const FILE_LIST_DIRECTORY: u32 = 0x0001;
const FILE_SHARE_READ: u32 = 0x0001;
const FILE_SHARE_WRITE: u32 = 0x0002;
/// Sans lui, surveiller un dossier empêcherait de le renommer ou de le supprimer.
const FILE_SHARE_DELETE: u32 = 0x0004;
const OPEN_EXISTING: u32 = 3;
/// Obligatoire pour ouvrir un dossier (et non un fichier).
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

const FILE_NOTIFY_CHANGE_FILE_NAME: u32 = 0x0001;
const FILE_NOTIFY_CHANGE_DIR_NAME: u32 = 0x0002;
const FILE_NOTIFY_CHANGE_SIZE: u32 = 0x0008;
const FILE_NOTIFY_CHANGE_LAST_WRITE: u32 = 0x0010;
const FILE_NOTIFY_CHANGE_CREATION: u32 = 0x0040;
/// Créations, suppressions, renommages (fichiers et dossiers), écritures.
const FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
    | FILE_NOTIFY_CHANGE_DIR_NAME
    | FILE_NOTIFY_CHANGE_SIZE
    | FILE_NOTIFY_CHANGE_LAST_WRITE
    | FILE_NOTIFY_CHANGE_CREATION;

const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
/// Mode « arrière-plan » d'un thread : priorité CPU, disque et mémoire
/// abaissées, pour ce thread seulement.
const THREAD_MODE_BACKGROUND_BEGIN: i32 = 0x0001_0000;

/// Trop de changements d'un coup : le système a perdu le fil, il faut tout
/// reparcourir.
pub const ERROR_NOTIFY_ENUM_DIR: i32 = 1022;
/// L'attente a été annulée par [`cancel_blocking_io`].
pub const ERROR_OPERATION_ABORTED: i32 = 995;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *mut c_void,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: Handle,
    ) -> Handle;

    fn ReadDirectoryChangesW(
        directory: Handle,
        buffer: *mut c_void,
        buffer_length: u32,
        watch_subtree: i32,
        notify_filter: u32,
        bytes_returned: *mut u32,
        overlapped: *mut c_void,
        completion_routine: *mut c_void,
    ) -> i32;

    fn CancelSynchronousIo(thread: Handle) -> i32;

    fn GetCurrentProcess() -> Handle;

    fn SetPriorityClass(process: Handle, priority_class: u32) -> i32;

    fn GetCurrentThread() -> Handle;

    fn SetThreadPriority(thread: Handle, priority: i32) -> i32;

    fn K32GetProcessMemoryInfo(process: Handle, counters: *mut ProcessMemoryCounters, size: u32) -> i32;

    fn GetLogicalDrives() -> u32;

    fn GetDriveTypeW(root_path_name: *const u16) -> u32;

    fn GetDiskFreeSpaceExW(
        directory_name: *const u16,
        free_bytes_available_to_caller: *mut u64,
        total_number_of_bytes: *mut u64,
        total_number_of_free_bytes: *mut u64,
    ) -> i32;

    fn GetVolumeInformationW(
        root_path_name: *const u16,
        volume_name_buffer: *mut u16,
        volume_name_size: u32,
        volume_serial_number: *mut u32,
        maximum_component_length: *mut u32,
        file_system_flags: *mut u32,
        file_system_name_buffer: *mut u16,
        file_system_name_size: u32,
    ) -> i32;

    fn SetThreadErrorMode(new_mode: u32, old_mode: *mut u32) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHFileOperationW(operation: *mut ShFileOpStruct) -> i32;

    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: Handle, path: *mut *mut u16) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(memory: *mut c_void);
}

/// `PROCESS_MEMORY_COUNTERS_EX` de la documentation Microsoft (`SIZE_T` =
/// `usize`), champ pour champ et dans le même ordre (`repr(C)`).
#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_usage: usize,
}

/// Mémoire du processus courant, en octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessMemory {
    /// Mémoire physique occupée en ce moment (« working set »).
    pub working_set: usize,
    /// Le plus haut « working set » depuis le lancement.
    pub peak_working_set: usize,
    /// Mémoire privée réservée (ce que le Gestionnaire des tâches affiche).
    pub private: usize,
}

/// Mémoire du processus courant.
pub fn process_memory() -> io::Result<ProcessMemory> {
    let mut counters = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        ..ProcessMemoryCounters::default()
    };
    // SAFETY: `counters` est une structure `repr(C)` conforme à
    // `PROCESS_MEMORY_COUNTERS_EX`, vivante pendant l'appel, dont la taille
    // exacte est passée (et rappelée dans `cb`) : la fonction n'écrit pas
    // au-delà. Le pseudo-handle du processus courant est toujours valide.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(ProcessMemory {
        working_set: counters.working_set_size,
        peak_working_set: counters.peak_working_set_size,
        private: counters.private_usage,
    })
}

/// Le chemin sous sa forme « verbatim » (`\\?\C:\…`, `\\?\UNC\serveur\…`),
/// la seule que `CreateFileW` accepte au-delà de 260 caractères (jalon 7).
/// La bibliothèque standard fait la même chose pour ses propres appels, mais
/// pas pour les nôtres. Un chemin verbatim n'est plus normalisé par Windows :
/// on le rend d'abord absolu (`std::path::absolute` retire `.`, `..` et les
/// `/`).
/// Renvoie le chemin en UTF-16, sans le zéro final.
fn verbatim(path: &Path) -> io::Result<Vec<u16>> {
    use std::path::{Component, Prefix};
    let path = std::path::absolute(path)?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let utf16 = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    Ok(match path.components().next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)) => [utf16(r"\\?\"), wide].concat(),
        // `\\serveur\partage\…` → `\\?\UNC\serveur\partage\…`
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..)) => {
            [utf16(r"\\?\UNC\"), wide[2..].to_vec()].concat()
        }
        // Déjà verbatim, forme d'appareil (`\\.\`) ou chemin sans lecteur.
        _ => wide,
    })
}

/// Un dossier ouvert pour la surveillance.
#[derive(Debug)]
pub struct Directory(OwnedHandle);

impl Directory {
    pub fn open(path: &Path) -> io::Result<Directory> {
        let mut wide = verbatim(path)?;
        wide.push(0);
        // SAFETY: `wide` est un chemin UTF-16 terminé par un zéro, qui vit
        // jusqu'à la fin de l'appel. Les attributs de sécurité et le modèle
        // sont nuls, ce que la documentation autorise.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                null_mut(),
            )
        };
        // INVALID_HANDLE_VALUE vaut -1.
        if handle.is_null() || handle.addr() == usize::MAX {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `handle` est valide (vérifié ci-dessus) et vient d'être
        // ouvert : personne d'autre ne le possède ni ne le fermera.
        Ok(Directory(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    /// Attend le prochain lot de changements dans le dossier (et ses
    /// sous-dossiers si `subtree`), et l'écrit dans `buffer`. Renvoie le nombre
    /// d'octets écrits ; 0 signifie que le tampon a débordé (il faut tout
    /// reparcourir). Sans `subtree` : l'explorateur ne surveille que le dossier
    /// affiché (jalon 10).
    pub fn read_changes(&self, buffer: &mut [u32], subtree: bool) -> io::Result<usize> {
        let mut returned: u32 = 0;
        let length = u32::try_from(std::mem::size_of_val(buffer)).unwrap_or(0xFFFF_FFFC);
        // SAFETY: `buffer` est aligné sur 4 octets (des `u32`, comme l'exige
        // l'API), long d'au moins `length` octets, et emprunté en exclusivité
        // pendant tout l'appel, qui est synchrone (pas d'OVERLAPPED) : le
        // système n'y écrit plus après le retour. `returned` vit pendant
        // l'appel. Le handle appartient à `self`, donc il est ouvert.
        let ok = unsafe {
            ReadDirectoryChangesW(
                self.0.as_raw_handle(),
                buffer.as_mut_ptr().cast(),
                length,
                i32::from(subtree),
                FILTER,
                &mut returned,
                null_mut(),
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(returned as usize)
    }
}

/// Demande l'annulation de l'appel bloquant en cours dans le thread
/// `thread`. Renvoie faux si ce thread n'était pas dans un appel bloquant.
pub fn cancel_blocking_io(thread: RawHandle) -> bool {
    // SAFETY: l'appelant passe le handle d'un thread qui n'a pas encore été
    // joint (`JoinHandle::as_raw_handle`), donc encore ouvert. L'appel ne
    // fait que demander une annulation ; il ne touche à aucune mémoire.
    unsafe { CancelSynchronousIo(thread) != 0 }
}

/// Passe le processus en priorité « inférieure à la normale » : l'indexation
/// laisse la main aux programmes de l'utilisateur.
pub fn lower_priority() -> io::Result<()> {
    // SAFETY: `GetCurrentProcess` renvoie un pseudo-handle toujours valide,
    // qu'il ne faut pas fermer ; `SetPriorityClass` ne prend que des valeurs.
    let ok = unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Passe le **thread courant** en mode arrière-plan : Windows abaisse sa
/// priorité CPU, mais aussi ses priorités d'accès au disque et à la mémoire.
/// Le reste du processus (l'interface du jalon 6) garde la priorité normale.
pub fn background_thread() -> io::Result<()> {
    // SAFETY: `GetCurrentThread` renvoie un pseudo-handle toujours valide,
    // qu'il ne faut pas fermer ; `SetThreadPriority` ne prend que des valeurs.
    // Le mode arrière-plan ne s'applique qu'au thread courant, comme l'exige
    // la documentation de `THREAD_MODE_BACKGROUND_BEGIN`.
    let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Jalon 10 : l'explorateur de fichiers (lecteurs, dossiers connus, Corbeille).
// ---------------------------------------------------------------------------

/// Le texte en UTF-16 terminé par un zéro, tel quel (sans forme verbatim).
fn wide_nul(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// Les lettres des lecteurs présents (`'C'`, `'D'`…), dans l'ordre.
pub fn logical_drives() -> Vec<char> {
    // SAFETY: aucun argument ; la fonction ne renvoie qu'un masque de bits.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| char::from(b'A' + i))
        .collect()
}

/// Types de lecteur, valeurs de `GetDriveTypeW` (0 et 1 : inconnu).
pub const DRIVE_REMOVABLE: u32 = 2;
pub const DRIVE_FIXED: u32 = 3;
pub const DRIVE_REMOTE: u32 = 4;
pub const DRIVE_CDROM: u32 = 5;
pub const DRIVE_RAMDISK: u32 = 6;

/// Le type du lecteur `root` (`C:\`) : une des constantes `DRIVE_*`. Ne lit
/// pas le disque : instantané, même pour un lecteur réseau déconnecté.
pub fn drive_type(root: &Path) -> u32 {
    let wide = wide_nul(root.as_os_str());
    // SAFETY: `wide` est terminé par un zéro et vit pendant l'appel.
    unsafe { GetDriveTypeW(wide.as_ptr()) }
}

const SEM_FAILCRITICALERRORS: u32 = 0x0001;

/// Coupe, pour le thread courant, les boîtes d'erreur du système (« Il n'y
/// a pas de disque dans le lecteur ») ; rétablit l'ancien mode à la fin.
struct QuietErrors(u32);

impl QuietErrors {
    fn new() -> QuietErrors {
        let mut old = 0;
        // SAFETY: `old` vit pendant l'appel ; la fonction n'y écrit qu'un `u32`.
        unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut old) };
        QuietErrors(old)
    }
}

impl Drop for QuietErrors {
    fn drop(&mut self) {
        // SAFETY: rétablit la valeur lue par `new` ; l'ancien mode n'est pas
        // demandé (pointeur nul, autorisé par la documentation).
        unsafe { SetThreadErrorMode(self.0, null_mut()) };
    }
}

/// Place libre (pour l'utilisateur courant) et place totale, en octets.
/// Lit le disque : l'appelant ne le demande pas pour un lecteur réseau, qui
/// peut mettre des secondes à répondre.
pub fn disk_space(root: &Path) -> Option<(u64, u64)> {
    let wide = wide_nul(root.as_os_str());
    let (mut free, mut total) = (0u64, 0u64);
    let _quiet = QuietErrors::new();
    // SAFETY: `wide` est terminé par un zéro ; `free` et `total` vivent
    // pendant l'appel ; le troisième compteur n'est pas demandé (nul,
    // autorisé).
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, null_mut()) };
    (ok != 0).then_some((free, total))
}

/// Le nom du volume (« Data », « USB »…), s'il en a un.
pub fn volume_label(root: &Path) -> Option<String> {
    let wide = wide_nul(root.as_os_str());
    // MAX_PATH + 1 : la taille maximale documentée.
    let mut name = [0u16; 261];
    let _quiet = QuietErrors::new();
    // SAFETY: `wide` est terminé par un zéro ; `name` vit pendant l'appel et
    // sa longueur exacte est passée ; les autres sorties ne sont pas
    // demandées (pointeurs nuls et taille 0, autorisés).
    let ok = unsafe {
        GetVolumeInformationW(
            wide.as_ptr(),
            name.as_mut_ptr(),
            name.len() as u32,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let label = String::from_utf16_lossy(&name[..len]);
    (!label.is_empty()).then_some(label)
}

/// `GUID` de la documentation Microsoft.
#[repr(C)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// `{5E6C858F-0E22-4760-9AFE-EA3317B67173}`
pub const FOLDERID_PROFILE: Guid = Guid {
    data1: 0x5E6C_858F,
    data2: 0x0E22,
    data3: 0x4760,
    data4: [0x9A, 0xFE, 0xEA, 0x33, 0x17, 0xB6, 0x71, 0x73],
};
/// `{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}`
pub const FOLDERID_DESKTOP: Guid = Guid {
    data1: 0xB4BF_CC3A,
    data2: 0xDB2C,
    data3: 0x424C,
    data4: [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41],
};
/// `{FDD39AD0-238F-46AF-ADB4-6C85480369C7}`
pub const FOLDERID_DOCUMENTS: Guid = Guid {
    data1: 0xFDD3_9AD0,
    data2: 0x238F,
    data3: 0x46AF,
    data4: [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7],
};
/// `{374DE290-123F-4565-9164-39C4925E467B}`
pub const FOLDERID_DOWNLOADS: Guid = Guid {
    data1: 0x374D_E290,
    data2: 0x123F,
    data3: 0x4565,
    data4: [0x91, 0x64, 0x39, 0xC4, 0x92, 0x5E, 0x46, 0x7B],
};
/// `{33E28130-4E1E-4676-835A-98395C3BC3BB}`
pub const FOLDERID_PICTURES: Guid = Guid {
    data1: 0x33E2_8130,
    data2: 0x4E1E,
    data3: 0x4676,
    data4: [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB],
};
/// `{4BD8D571-6D19-48D3-BE97-422220080E43}`
pub const FOLDERID_MUSIC: Guid = Guid {
    data1: 0x4BD8_D571,
    data2: 0x6D19,
    data3: 0x48D3,
    data4: [0xBE, 0x97, 0x42, 0x22, 0x20, 0x08, 0x0E, 0x43],
};
/// `{18989B1D-99B5-455B-841C-AB7C74E4DDFC}`
pub const FOLDERID_VIDEOS: Guid = Guid {
    data1: 0x1898_9B1D,
    data2: 0x99B5,
    data3: 0x455B,
    data4: [0x84, 0x1C, 0xAB, 0x7C, 0x74, 0xE4, 0xDD, 0xFC],
};

/// Le chemin d'un dossier connu. Le Bureau ou les Documents peuvent être
/// redirigés (OneDrive) : seul le système sait où ils sont vraiment.
pub fn known_folder(id: &Guid) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut raw: *mut u16 = null_mut();
    // SAFETY: `id` est un GUID `repr(C)` valide pendant l'appel ; aucun
    // drapeau, pas de jeton (utilisateur courant) ; `raw` reçoit un pointeur
    // alloué par le système, libéré ci-dessous dans tous les cas, même en
    // cas d'échec (la documentation le demande).
    let hr = unsafe { SHGetKnownFolderPath(id, 0, null_mut(), &mut raw) };
    let path = if hr >= 0 && !raw.is_null() {
        let mut len = 0;
        // SAFETY: en cas de succès, `raw` est une chaîne UTF-16 terminée par
        // un zéro : on lit jusqu'au zéro, sans le dépasser.
        while unsafe { *raw.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: les `len` caractères lus ci-dessus sont valides et ne sont
        // libérés qu'après la copie dans `OsString`.
        let units = unsafe { std::slice::from_raw_parts(raw, len) };
        Some(std::path::PathBuf::from(std::ffi::OsString::from_wide(units)))
    } else {
        None
    };
    // SAFETY: `raw` vient de `SHGetKnownFolderPath`, ou est nul (accepté).
    unsafe { CoTaskMemFree(raw.cast()) };
    path
}

/// `SHFILEOPSTRUCTW` de la documentation Microsoft. En 64 bits, l'alignement
/// naturel de `repr(C)` donne la disposition de `shellapi.h` (56 octets,
/// vérifié à la compilation ci-dessous) ; en 32 bits, la structure Windows
/// est compactée (`pack(1)`), ce que ce code ne gère pas.
#[repr(C)]
struct ShFileOpStruct {
    hwnd: Handle,
    func: u32,
    from: *const u16,
    to: *const u16,
    flags: u16,
    any_operations_aborted: i32,
    name_mappings: *mut c_void,
    progress_title: *const u16,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<ShFileOpStruct>() == 56);
#[cfg(not(target_pointer_width = "64"))]
compile_error!("SHFILEOPSTRUCTW n'est déclarée que pour Windows 64 bits");

const FO_DELETE: u32 = 0x0003;
const FOF_SILENT: u16 = 0x0004;
const FOF_NOCONFIRMATION: u16 = 0x0010;
const FOF_ALLOWUNDO: u16 = 0x0040;
const FOF_NOERRORUI: u16 = 0x0400;
/// Garde-fou : si un élément ne peut pas aller à la Corbeille (trop gros,
/// Corbeille désactivée sur ce lecteur), Windows **demande** avant de le
/// supprimer définitivement, malgré `FOF_NOCONFIRMATION`. Sans ce drapeau,
/// cette suppression définitive serait silencieuse.
const FOF_WANTNUKEWARNING: u16 = 0x4000;

/// Ce que `SHFileOperationW` a fait.
#[derive(Debug, PartialEq, Eq)]
pub enum RecycleOutcome {
    Done,
    /// L'utilisateur a refusé (la boîte « supprimer définitivement ? »).
    Aborted,
    /// Code d'erreur de `SHFileOperationW` (ce ne sont pas ceux de
    /// `GetLastError`).
    Failed(i32),
}

/// Envoie `paths` à la Corbeille, en une seule opération. L'appelant a
/// vérifié qu'ils sont absolus, sans forme verbatim, de moins de 260
/// caractères, et sur un lecteur fixe.
pub fn recycle(paths: &[&Path]) -> RecycleOutcome {
    if paths.is_empty() {
        return RecycleOutcome::Done;
    }
    // Chemins séparés par des zéros, liste terminée par deux zéros.
    let mut from: Vec<u16> = Vec::new();
    for path in paths {
        from.extend(path.as_os_str().encode_wide());
        from.push(0);
    }
    from.push(0);
    let mut operation = ShFileOpStruct {
        hwnd: null_mut(),
        func: FO_DELETE,
        from: from.as_ptr(),
        to: std::ptr::null(),
        flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING,
        any_operations_aborted: 0,
        name_mappings: null_mut(),
        progress_title: std::ptr::null(),
    };
    // SAFETY: `operation` est une `SHFILEOPSTRUCTW` conforme (taille vérifiée
    // à la compilation), vivante pendant l'appel, qui est synchrone. `from`
    // est une liste terminée par deux zéros qui vit jusqu'à la fin de la
    // fonction. Pas de destination (suppression), pas de fenêtre parente, pas
    // de table des renommages demandée.
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code != 0 {
        RecycleOutcome::Failed(code)
    } else if operation.any_operations_aborted != 0 {
        RecycleOutcome::Aborted
    } else {
        RecycleOutcome::Done
    }
}
