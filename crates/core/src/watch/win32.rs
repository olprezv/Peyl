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
//! | `TzSpecificLocalTimeToSystemTime`, `SystemTimeToFileTime` | minuit local des filtres `modifié:` (jalon 11) |
//! | `CopyFileExW`            | copier sans écraser, avec progression (jalon 11)      |
//! | `MoveFileExW`            | déplacer ou renommer sans remplacer (jalon 11)        |
//! | `SHGetFileInfoW`         | `shell32` : icône et nom de type (jalon 11)           |
//! | `CoInitializeEx`, `CoUninitialize` | `ole32` : COM, exigé par la précédente      |
//! | `GetIconInfo`, `DestroyIcon`, `GetDC`, `ReleaseDC` | `user32` : lire l'icône (jalon 11) |
//! | `GetObjectW`, `GetDIBits`, `DeleteObject` | `gdi32` : ses pixels (jalon 11)      |
//! | `AssocQueryStringW`      | `shlwapi` : le programme qui ouvre un type (jalon 11) |
//! | `SHCreateItemFromParsingName` + `IShellItemImageFactory::GetImage` | `shell32` : vignettes (jalon 14) |
//! | `GetFileAttributesW`     | fichiers dans le nuage, à ne pas télécharger (jalon 14) |
//! | `RoActivateInstance`, `RoGetActivationFactory`, `WindowsCreateString` | `runtimeobject` : WinRT, pour `Windows.Data.Pdf` (jalon 14) |
//! | `CreateRandomAccessStreamOnFile`, `CreateStreamOverRandomAccessStream` | `shcore` : flux pour le moteur PDF de Windows (jalon 14) |
//! | `RegOpenKeyExW`, `RegEnumKeyExW`, `RegGetValueW`, `RegCloseKey` | `advapi32` : programmes installés, en lecture seule (Norl, jalon 16) |
//! | `GdiplusStartup`, `GdipCreateBitmapFromFile`, `GdipImageRotateFlip`, `GdipSaveImageToFile` | `gdiplus` : retourner une image à l'envers avant l'OCR (jalon 19) |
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

    fn CopyFileExW(
        existing_file_name: *const u16,
        new_file_name: *const u16,
        progress_routine: Option<ProgressRoutine>,
        data: *mut c_void,
        cancel: *mut i32,
        copy_flags: u32,
    ) -> i32;

    fn MoveFileExW(existing_file_name: *const u16, new_file_name: *const u16, flags: u32) -> i32;

    fn TzSpecificLocalTimeToSystemTime(
        time_zone: *const c_void,
        local_time: *const SystemTime,
        universal_time: *mut SystemTime,
    ) -> i32;

    fn SystemTimeToFileTime(system_time: *const SystemTime, file_time: *mut FileTime) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHFileOperationW(operation: *mut ShFileOpStruct) -> i32;

    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: Handle, path: *mut *mut u16) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(memory: *mut c_void);

    fn CoInitializeEx(reserved: *mut c_void, co_init: u32) -> i32;

    fn CoUninitialize();
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetFileInfoW(
        path: *const u16,
        file_attributes: u32,
        info: *mut ShFileInfo,
        info_size: u32,
        flags: u32,
    ) -> usize;
}

#[link(name = "shlwapi")]
unsafe extern "system" {
    fn AssocQueryStringW(
        flags: u32,
        string: u32,
        assoc: *const u16,
        extra: *const u16,
        out: *mut u16,
        out_len: *mut u32,
    ) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn DestroyIcon(icon: Handle) -> i32;

    fn GetIconInfo(icon: Handle, info: *mut IconInfo) -> i32;

    fn GetDC(window: Handle) -> Handle;

    fn ReleaseDC(window: Handle, dc: Handle) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetObjectW(object: Handle, size: i32, out: *mut c_void) -> i32;

    fn GetDIBits(
        dc: Handle,
        bitmap: Handle,
        start: u32,
        lines: u32,
        bits: *mut c_void,
        info: *mut BitmapInfo,
        usage: u32,
    ) -> i32;

    fn DeleteObject(object: Handle) -> i32;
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

// ---------------------------------------------------------------------------
// Jalon 11 : dates locales des filtres `modifié:`.
// ---------------------------------------------------------------------------

/// `SYSTEMTIME` de la documentation Microsoft : huit `WORD`.
#[repr(C)]
#[derive(Default)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

/// `FILETIME` : centaines de nanosecondes depuis le 1er janvier 1601 (UTC).
#[repr(C)]
#[derive(Default)]
struct FileTime {
    low: u32,
    high: u32,
}

/// Centaines de nanosecondes entre 1601 et 1970.
const EPOCH_1601_TO_1970: i64 = 116_444_736_000_000_000;

/// Minuit (heure locale, avec l'heure d'été du jour) du jour donné, en
/// nanosecondes UTC depuis 1970. `None` pour une date que Windows refuse.
pub fn local_midnight_utc_ns(year: i32, month: u32, day: u32) -> Option<i64> {
    let local = SystemTime {
        year: u16::try_from(year).ok()?,
        month: u16::try_from(month).ok()?,
        day: u16::try_from(day).ok()?,
        ..SystemTime::default()
    };
    let mut utc = SystemTime::default();
    let mut file = FileTime::default();
    // SAFETY: `local`, `utc` et `file` sont des structures `repr(C)` conformes,
    // vivantes pendant les appels ; un fuseau nul désigne le fuseau courant
    // (documenté). Les deux fonctions ne font qu'écrire dans leurs sorties.
    let ok = unsafe {
        TzSpecificLocalTimeToSystemTime(std::ptr::null(), &local, &mut utc) != 0
            && SystemTimeToFileTime(&utc, &mut file) != 0
    };
    if !ok {
        return None;
    }
    let ticks = (i64::from(file.high) << 32) | i64::from(file.low);
    (ticks - EPOCH_1601_TO_1970).checked_mul(100)
}

// ---------------------------------------------------------------------------
// Jalon 11 : copier et déplacer sans jamais écraser.
// ---------------------------------------------------------------------------

/// `LPPROGRESS_ROUTINE` : appelée par `CopyFileExW` au fil de la copie.
type ProgressRoutine = unsafe extern "system" fn(
    total_file_size: i64,
    total_bytes_transferred: i64,
    stream_size: i64,
    stream_bytes_transferred: i64,
    stream_number: u32,
    callback_reason: u32,
    source_file: Handle,
    destination_file: Handle,
    data: *mut c_void,
) -> u32;

const PROGRESS_CONTINUE: u32 = 0;
const PROGRESS_CANCEL: u32 = 1;
/// La copie échoue si la destination existe : **jamais d'écrasement**, et sans
/// course (c'est le système qui le vérifie, au moment de créer le fichier).
const COPY_FILE_FAIL_IF_EXISTS: u32 = 0x0000_0001;
/// Le déplacement demande une copie (autre volume).
pub const ERROR_NOT_SAME_DEVICE: i32 = 17;

/// Ce que la routine de progression reçoit par `data`.
struct CopyContext<'a> {
    cancel: &'a std::sync::atomic::AtomicBool,
    on_bytes: &'a mut dyn FnMut(u64),
}

unsafe extern "system" fn copy_progress(
    _total_file_size: i64,
    total_bytes_transferred: i64,
    _stream_size: i64,
    _stream_bytes_transferred: i64,
    _stream_number: u32,
    _callback_reason: u32,
    _source_file: Handle,
    _destination_file: Handle,
    data: *mut c_void,
) -> u32 {
    // SAFETY: `data` est le `CopyContext` passé par `copy_file`, qui vit
    // jusqu'au retour de `CopyFileExW` ; la routine est appelée sur le thread
    // de l'appel, jamais après son retour : l'emprunt exclusif est respecté.
    let context = unsafe { &mut *data.cast::<CopyContext<'_>>() };
    (context.on_bytes)(u64::try_from(total_bytes_transferred).unwrap_or(0));
    if context.cancel.load(std::sync::atomic::Ordering::Relaxed) {
        PROGRESS_CANCEL
    } else {
        PROGRESS_CONTINUE
    }
}

/// Copie un fichier (attributs, dates et flux secondaires compris, comme
/// l'Explorateur), en refusant d'écraser. `on_bytes` reçoit le nombre
/// d'octets copiés de ce fichier ; `cancel` interrompt la copie, et Windows
/// supprime alors le fichier commencé. Chemins longs acceptés.
pub fn copy_file(
    from: &Path,
    to: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    on_bytes: &mut dyn FnMut(u64),
) -> io::Result<()> {
    let mut from = verbatim(from)?;
    from.push(0);
    let mut to = verbatim(to)?;
    to.push(0);
    let mut context = CopyContext { cancel, on_bytes };
    // SAFETY: chemins UTF-16 terminés par un zéro, vivants pendant l'appel ;
    // `context` vit pendant tout l'appel (synchrone) et n'est lu que par
    // `copy_progress`, sur ce thread. Pas de drapeau d'annulation partagé
    // (pointeur nul, permis) : l'annulation passe par la routine.
    let ok = unsafe {
        CopyFileExW(
            from.as_ptr(),
            to.as_ptr(),
            Some(copy_progress),
            (&raw mut context).cast(),
            null_mut(),
            COPY_FILE_FAIL_IF_EXISTS,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Renomme ou déplace **sur le même volume**, sans jamais remplacer : échoue
/// avec `ERROR_ALREADY_EXISTS` si la cible existe (vérifié par le système,
/// sans course), et avec `ERROR_NOT_SAME_DEVICE` s'il faudrait copier.
pub fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let mut from = verbatim(from)?;
    from.push(0);
    let mut to = verbatim(to)?;
    to.push(0);
    // SAFETY: chemins UTF-16 terminés par un zéro, vivants pendant l'appel.
    // Drapeaux 0 : ni remplacement, ni copie entre volumes.
    let ok = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Jalon 11 : icônes et noms de types de Windows.
// ---------------------------------------------------------------------------

/// `SHFILEINFOW` (696 octets en 64 bits, vérifié ci-dessous).
#[repr(C)]
struct ShFileInfo {
    icon: Handle,
    icon_index: i32,
    attributes: u32,
    display_name: [u16; 260],
    type_name: [u16; 80],
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<ShFileInfo>() == 696);

/// `ICONINFO` (32 octets en 64 bits).
#[repr(C)]
struct IconInfo {
    is_icon: i32,
    hotspot_x: u32,
    hotspot_y: u32,
    mask: Handle,
    color: Handle,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<IconInfo>() == 32);

/// `BITMAP` (32 octets en 64 bits) : seules la largeur et la hauteur servent.
#[repr(C)]
struct Bitmap {
    kind: i32,
    width: i32,
    height: i32,
    width_bytes: i32,
    planes: u16,
    bits_pixel: u16,
    bits: *mut c_void,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Bitmap>() == 32);

/// `BITMAPINFOHEADER` (40 octets) suivi de place pour trois masques de
/// couleur, au cas où le pilote en écrirait.
#[repr(C)]
struct BitmapInfo {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels_per_meter: i32,
    y_pels_per_meter: i32,
    clr_used: u32,
    clr_important: u32,
    masks: [u32; 3],
}

const SHGFI_ICON: u32 = 0x0000_0100;
const SHGFI_TYPENAME: u32 = 0x0000_0400;
const SHGFI_USEFILEATTRIBUTES: u32 = 0x0000_0010;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0010;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0080;
const COINIT_APARTMENTTHREADED: u32 = 0x2;
const DIB_RGB_COLORS: u32 = 0;
/// Plus grande icône acceptée (une « grande » icône fait 32 à 64 pixels
/// selon l'échelle de l'écran).
const MAX_ICON: i32 = 256;

/// Une icône de Windows, prête à encoder.
pub struct ShellIcon {
    pub width: u32,
    pub height: u32,
    /// Pixels RVBA, lignes de haut en bas.
    pub rgba: Vec<u8>,
    /// Nom du type dans la langue de Windows (« Dossier de fichiers »…).
    pub type_name: String,
}

/// COM initialisé pour ce thread le temps d'un appel (`SHGetFileInfoW` le
/// demande), et seulement s'il ne l'était pas déjà.
struct ComScope(bool);

impl ComScope {
    fn new() -> ComScope {
        // SAFETY: argument réservé nul (exigé). S_OK (0) et S_FALSE (1)
        // demandent un `CoUninitialize` ; un autre mode déjà choisi pour ce
        // thread (RPC_E_CHANGED_MODE, négatif) n'en demande pas.
        let hr = unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED) };
        ComScope(hr >= 0)
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: équilibre le `CoInitializeEx` réussi de `new`, sur ce thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// L'icône et le nom de type de `path`. Avec `generic`, d'après le seul nom
/// (`x.pdf`, ou un dossier si `is_dir`), sans lire le disque : une icône par
/// extension. Sans, l'icône propre au fichier (`.exe`, `.lnk`, `.ico`).
pub fn shell_icon(path: &Path, generic: bool, is_dir: bool) -> Option<ShellIcon> {
    let _com = ComScope::new();
    let wide = wide_nul(path.as_os_str());
    // SAFETY: `ShFileInfo` est `repr(C)`, de taille vérifiée ; les zéros sont
    // une valeur valide pour tous ses champs (entiers, pointeur nul).
    let mut info: ShFileInfo = unsafe { std::mem::zeroed() };
    let (attributes, flags) = if generic {
        let attributes = if is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        (attributes, SHGFI_ICON | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES)
    } else {
        (0, SHGFI_ICON | SHGFI_TYPENAME)
    };
    // SAFETY: `wide` est terminé par un zéro ; `info` vit pendant l'appel et
    // sa taille exacte est passée. L'icône rendue nous appartient : elle est
    // détruite plus bas dans tous les cas.
    let ok = unsafe {
        SHGetFileInfoW(
            wide.as_ptr(),
            attributes,
            &mut info,
            std::mem::size_of::<ShFileInfo>() as u32,
            flags,
        )
    };
    if ok == 0 || info.icon.is_null() {
        return None;
    }
    let len = info.type_name.iter().position(|&c| c == 0).unwrap_or(80);
    let type_name = String::from_utf16_lossy(&info.type_name[..len]);
    let pixels = icon_pixels(info.icon);
    // SAFETY: `info.icon` vient de `SHGetFileInfoW` avec SHGFI_ICON :
    // l'appelant doit la détruire, une fois.
    unsafe { DestroyIcon(info.icon) };
    let (width, height, rgba) = pixels?;
    Some(ShellIcon {
        width,
        height,
        rgba,
        type_name,
    })
}

/// Les pixels RVBA d'une icône en couleurs.
fn icon_pixels(icon: Handle) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: zéros valides pour `IconInfo` (entiers et pointeurs nuls).
    let mut info: IconInfo = unsafe { std::mem::zeroed() };
    // SAFETY: `icon` est valide (vient d'être obtenue) ; `info` vit pendant
    // l'appel. Les deux bitmaps rendues sont à nous : supprimées plus bas.
    if unsafe { GetIconInfo(icon, &mut info) } == 0 {
        return None;
    }
    let result = if info.color.is_null() {
        None
    } else {
        read_icon(&info)
    };
    // SAFETY: bitmaps créées par `GetIconInfo` pour nous, supprimées une fois
    // (un handle nul est refusé sans dommage).
    unsafe {
        DeleteObject(info.color);
        DeleteObject(info.mask);
    }
    result
}

fn read_icon(info: &IconInfo) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: zéros valides pour `Bitmap`.
    let mut bitmap: Bitmap = unsafe { std::mem::zeroed() };
    // SAFETY: `info.color` est une bitmap valide ; `bitmap` vit pendant
    // l'appel et sa taille exacte est passée.
    let got = unsafe {
        GetObjectW(
            info.color,
            std::mem::size_of::<Bitmap>() as i32,
            (&raw mut bitmap).cast(),
        )
    };
    let (w, h) = (bitmap.width, bitmap.height);
    if got == 0 || w <= 0 || h <= 0 || w > MAX_ICON || h > MAX_ICON {
        return None;
    }
    let size = (w * h * 4) as usize;
    let mut color = vec![0u8; size];
    let mut mask = vec![0u8; size];
    // SAFETY: le DC de l'écran (fenêtre nulle) est toujours disponible ; il
    // est rendu par `ReleaseDC` ci-dessous.
    let dc = unsafe { GetDC(null_mut()) };
    if dc.is_null() {
        return None;
    }
    let read = |bitmap: Handle, out: &mut [u8]| -> bool {
        let mut header = BitmapInfo {
            size: 40,
            width: w,
            // Négatif : lignes de haut en bas.
            height: -h,
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_pels_per_meter: 0,
            y_pels_per_meter: 0,
            clr_used: 0,
            clr_important: 0,
            masks: [0; 3],
        };
        // SAFETY: `out` fait exactement `w × h × 4` octets, ce qu'écrit un
        // en-tête 32 bits de `w × h` ; `header` a la place de ses masques ;
        // `bitmap` n'est sélectionnée dans aucun DC (exigé par GetDIBits).
        let lines = unsafe {
            GetDIBits(
                dc,
                bitmap,
                0,
                h as u32,
                out.as_mut_ptr().cast(),
                &mut header,
                DIB_RGB_COLORS,
            )
        };
        lines == h
    };
    let ok = read(info.color, &mut color);
    let has_mask = !info.mask.is_null() && read(info.mask, &mut mask);
    // SAFETY: rend le DC obtenu par `GetDC(null)`.
    unsafe { ReleaseDC(null_mut(), dc) };
    if !ok {
        return None;
    }
    // BGRA → RVBA. Une icône ancienne n'a pas d'alpha (tout à 0) : la
    // transparence vient alors du masque (noir = opaque).
    let no_alpha = color.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
    for (i, pixel) in color.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        pixel.swap(0, 2);
        if no_alpha {
            let transparent = has_mask && mask[i * 4] != 0;
            pixel[3] = if transparent { 0 } else { 255 };
        }
    }
    Some((w as u32, h as u32, color))
}

// ---------------------------------------------------------------------------
// Jalon 11 : le programme qui ouvre un type de fichier.
// ---------------------------------------------------------------------------

const ASSOCF_NOTRUNCATE: u32 = 0x0000_0020;
const ASSOCSTR_EXECUTABLE: u32 = 2;

/// Le programme associé à l'extension `ext` (`.pdf`) pour « ouvrir », tel que
/// l'Explorateur le lancerait.
pub fn associated_executable(ext: &str) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let _com = ComScope::new();
    let assoc = wide_nul(std::ffi::OsStr::new(ext));
    let mut buffer = vec![0u16; 1024];
    let mut len = buffer.len() as u32;
    // SAFETY: `assoc` est terminé par un zéro ; verbe nul = « open » (documenté) ;
    // `buffer` vit pendant l'appel et sa longueur en caractères est passée dans
    // `len`, que la fonction met à jour (zéro final compris).
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_NOTRUNCATE,
            ASSOCSTR_EXECUTABLE,
            assoc.as_ptr(),
            std::ptr::null(),
            buffer.as_mut_ptr(),
            &mut len,
        )
    };
    if hr != 0 {
        return None;
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    (end > 0).then(|| std::path::PathBuf::from(std::ffi::OsString::from_wide(&buffer[..end])))
}

// ---------------------------------------------------------------------------
// Jalon 14 : les vignettes de Windows (`IShellItemImageFactory`).
// ---------------------------------------------------------------------------

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHCreateItemFromParsingName(
        path: *const u16,
        bind_context: *mut c_void,
        riid: *const Guid,
        out: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileAttributesW(path: *const u16) -> u32;
}

/// `{BCC18B79-BA16-442F-80C4-8A59C30C463B}` (`ShObjIdl_core.h`).
const IID_ISHELLITEMIMAGEFACTORY: Guid = Guid {
    data1: 0xbcc1_8b79,
    data2: 0xba16,
    data3: 0x442f,
    data4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
};

/// `SIIGBF_*` (`ShObjIdl_core.h`).
const SIIGBF_RESIZETOFIT: u32 = 0x0;
const SIIGBF_BIGGERSIZEOK: u32 = 0x1;
const SIIGBF_ICONONLY: u32 = 0x4;
const SIIGBF_THUMBNAILONLY: u32 = 0x8;

/// Fichiers « dans le nuage » (OneDrive…) : lire leur contenu les
/// téléchargerait. On n'en demande que l'icône.
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;

fn is_cloud(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

/// Vrai si `path` est un fichier « dans le nuage » (OneDrive…) dont le contenu
/// n'est pas sur le disque : le lire le téléchargerait.
pub fn cloud_placeholder(path: &Path) -> bool {
    let wide = wide_nul(path.as_os_str());
    // SAFETY: `wide` est terminé par un zéro et vit pendant l'appel.
    let attributes = unsafe { GetFileAttributesW(wide.as_ptr()) };
    attributes != INVALID_FILE_ATTRIBUTES && is_cloud(attributes)
}

/// Plus grande vignette acceptée (côté, en pixels).
pub const MAX_THUMBNAIL: u32 = 1024;

/// `SIZE` (`windef.h`).
#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    cx: i32,
    cy: i32,
}

/// La table de méthodes d'`IShellItemImageFactory`, dans l'ordre du SDK :
/// les trois d'`IUnknown`, puis `GetImage`. Seules `release` et `GetImage`
/// servent ; les autres gardent les places.
#[repr(C)]
#[allow(dead_code)]
struct ImageFactoryVtbl {
    query_interface: unsafe extern "system" fn(*mut ImageFactory, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut ImageFactory) -> u32,
    release: unsafe extern "system" fn(*mut ImageFactory) -> u32,
    get_image: unsafe extern "system" fn(*mut ImageFactory, Size, u32, *mut Handle) -> i32,
}

#[repr(C)]
struct ImageFactory {
    vtbl: *const ImageFactoryVtbl,
}

/// Une vignette, prête à encoder.
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    /// Pixels RVBA, lignes de haut en bas, alpha non prémultiplié.
    pub rgba: Vec<u8>,
    /// Vraie vignette (le contenu du fichier) ; sinon, une grande icône.
    pub real: bool,
}

/// L'objet `IShellItemImageFactory` d'un chemin, relâché à la fin.
struct Factory(*mut ImageFactory);

impl Drop for Factory {
    fn drop(&mut self) {
        // SAFETY: `self.0` vient d'un `SHCreateItemFromParsingName` réussi, qui
        // nous en a donné une référence ; elle est rendue une fois.
        unsafe { ((*(*self.0).vtbl).release)(self.0) };
    }
}

/// La vignette de `path` que montre l'Explorateur, dans un carré de `size`
/// pixels au plus : la première page d'un PDF ou d'un document Office, une
/// image réduite, l'image d'une vidéo… selon les modules installés. Sans
/// vignette (ou pour un fichier dans le nuage), sa grande icône, avec
/// `real = false`.
pub fn shell_thumbnail(path: &Path, size: u32) -> Option<Thumbnail> {
    let size = size.clamp(16, MAX_THUMBNAIL) as i32;
    let _com = ComScope::new();
    let wide = wide_nul(path.as_os_str());
    // SAFETY: `wide` est terminé par un zéro et vit pendant l'appel.
    let attributes = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attributes == INVALID_FILE_ATTRIBUTES {
        return None;
    }
    // Un fichier dans le nuage, ou un dossier (sa vignette lirait ses
    // fichiers) : l'icône seulement.
    let cloud = is_cloud(attributes) || attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `wide` est terminé par un zéro ; contexte de liaison nul
    // (permis) ; `raw` reçoit une interface du type demandé, ou rien.
    let hr = unsafe {
        SHCreateItemFromParsingName(wide.as_ptr(), null_mut(), &IID_ISHELLITEMIMAGEFACTORY, &mut raw)
    };
    if hr < 0 || raw.is_null() {
        return None;
    }
    let factory = Factory(raw.cast());
    let first = if cloud {
        SIIGBF_ICONONLY
    } else {
        SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY
    };
    let (bitmap, real) = match get_image(&factory, size, first) {
        Some(bitmap) => (bitmap, !cloud),
        None if !cloud => (get_image(&factory, size, SIIGBF_ICONONLY)?, false),
        None => return None,
    };
    let pixels = read_bitmap(bitmap, MAX_THUMBNAIL as i32 * 2);
    // SAFETY: la bitmap rendue par `GetImage` appartient à l'appelant : elle
    // est supprimée une fois, après lecture.
    unsafe { DeleteObject(bitmap) };
    let (width, height, mut rgba) = pixels?;
    bgra_to_rgba(&mut rgba);
    Some(Thumbnail {
        width,
        height,
        rgba,
        real,
    })
}

fn get_image(factory: &Factory, size: i32, flags: u32) -> Option<Handle> {
    let mut bitmap: Handle = null_mut();
    // SAFETY: `factory.0` est une interface valide (relâchée seulement au
    // `drop`) ; sa table suit l'ordre du SDK ; `bitmap` reçoit une bitmap à
    // nous, ou reste nulle.
    let hr = unsafe {
        ((*(*factory.0).vtbl).get_image)(factory.0, Size { cx: size, cy: size }, flags, &mut bitmap)
    };
    (hr >= 0 && !bitmap.is_null()).then_some(bitmap)
}

/// Les pixels BGRA d'une bitmap (lignes de haut en bas), si elle ne dépasse
/// pas `max` pixels de côté.
fn read_bitmap(bitmap: Handle, max: i32) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: zéros valides pour `Bitmap`.
    let mut info: Bitmap = unsafe { std::mem::zeroed() };
    // SAFETY: `bitmap` est une bitmap valide ; `info` vit pendant l'appel et
    // sa taille exacte est passée.
    let got = unsafe {
        GetObjectW(
            bitmap,
            std::mem::size_of::<Bitmap>() as i32,
            (&raw mut info).cast(),
        )
    };
    let (w, h) = (info.width, info.height.abs());
    if got == 0 || w <= 0 || h <= 0 || w > max || h > max {
        return None;
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    // SAFETY: le DC de l'écran (fenêtre nulle) est toujours disponible ; il
    // est rendu par `ReleaseDC` ci-dessous.
    let dc = unsafe { GetDC(null_mut()) };
    if dc.is_null() {
        return None;
    }
    let mut header = BitmapInfo {
        size: 40,
        width: w,
        // Négatif : lignes de haut en bas.
        height: -h,
        planes: 1,
        bit_count: 32,
        compression: 0,
        size_image: 0,
        x_pels_per_meter: 0,
        y_pels_per_meter: 0,
        clr_used: 0,
        clr_important: 0,
        masks: [0; 3],
    };
    // SAFETY: `out` fait exactement `w × h × 4` octets, ce qu'écrit un en-tête
    // 32 bits de `w × h` ; `header` a la place de ses masques ; `bitmap`
    // n'est sélectionnée dans aucun DC.
    let lines = unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            out.as_mut_ptr().cast(),
            &mut header,
            DIB_RGB_COLORS,
        )
    };
    // SAFETY: rend le DC obtenu par `GetDC(null)`.
    unsafe { ReleaseDC(null_mut(), dc) };
    (lines == h).then_some((w as u32, h as u32, out))
}

/// BGRA (éventuellement prémultiplié) → RVBA ordinaire. Sans alpha du tout
/// (une photo), l'image est opaque. Avec un alpha où aucune couleur ne le
/// dépasse, elle est prémultipliée (icônes) : on divise.
fn bgra_to_rgba(pixels: &mut [u8]) {
    let chunks = pixels.as_chunks_mut::<4>().0;
    let no_alpha = chunks.iter().all(|p| p[3] == 0);
    let premultiplied = !no_alpha && chunks.iter().all(|p| p[0].max(p[1]).max(p[2]) <= p[3]);
    for p in chunks.iter_mut() {
        p.swap(0, 2);
        if no_alpha {
            p[3] = 255;
        } else if premultiplied && p[3] > 0 && p[3] < 255 {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Jalon 14 : rendre une page de PDF avec le moteur de Windows (`Windows.Data.Pdf`).
//
// Windows n'a pas de module de vignettes PDF par défaut : `GetImage` ne rend
// que l'icône. Le moteur PDF intégré à Windows 10 et 11 (`Windows.Data.Pdf`,
// une API WinRT) sait, lui, dessiner n'importe quelle page en PNG. Chemin
// suivi, sans l'API asynchrone de `StorageFile` :
//
//   CreateRandomAccessStreamOnFile (shcore)      → IRandomAccessStream (lecture)
//   PdfDocument.LoadFromStreamAsync (statique)   → IPdfDocument
//   IPdfDocument.GetPage(n)                      → IPdfPage
//   IPdfPage.RenderWithOptionsToStreamAsync      → PNG dans un InMemoryRandomAccessStream
//   CreateStreamOverRandomAccessStream (shcore)  → IStream, lu avec Seek/Read
//
// Les opérations asynchrones sont attendues en interrogeant `IAsyncInfo::Status`
// (thread COM « multithread » : elles se terminent sur le pool de Windows).
// Les méthodes sont appelées par leur rang dans la table de l'interface, relevé
// dans les en-têtes du SDK (`windows.data.pdf.h`, `asyncinfo.h`,
// `objidlbase.h`) : 0 à 2 pour `IUnknown`, 3 à 5 pour `IInspectable`.
// ---------------------------------------------------------------------------

type HString = *mut c_void;

#[link(name = "runtimeobject")]
unsafe extern "system" {
    fn RoActivateInstance(class: HString, instance: *mut *mut c_void) -> i32;

    fn RoGetActivationFactory(class: HString, iid: *const Guid, factory: *mut *mut c_void) -> i32;

    fn WindowsCreateString(source: *const u16, length: u32, out: *mut HString) -> i32;

    fn WindowsDeleteString(string: HString) -> i32;
}

#[link(name = "shcore")]
unsafe extern "system" {
    fn CreateRandomAccessStreamOnFile(
        path: *const u16,
        access_mode: u32,
        iid: *const Guid,
        out: *mut *mut c_void,
    ) -> i32;

    fn CreateStreamOverRandomAccessStream(
        stream: *mut c_void,
        iid: *const Guid,
        out: *mut *mut c_void,
    ) -> i32;
}

const COINIT_MULTITHREADED: u32 = 0x0;
/// `FileAccessMode_Read` (`windows.storage.h`).
const FILE_ACCESS_READ: u32 = 0;
/// `AsyncStatus` (`asyncinfo.h`).
const ASYNC_COMPLETED: i32 = 1;
const ASYNC_STARTED: i32 = 0;
/// Au-delà, le rendu est abandonné (PDF énorme ou abîmé).
const PDF_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
    Guid {
        data1,
        data2,
        data3,
        data4,
    }
}

/// `IRandomAccessStream` (`windows.storage.streams.h`).
const IID_IRANDOMACCESSSTREAM: Guid = guid(
    0x905a_0fe1,
    0xbc53,
    0x11df,
    [0x8c, 0x49, 0x00, 0x1e, 0x4f, 0xc6, 0x86, 0xda],
);
/// `IPdfDocumentStatics` (`windows.data.pdf.h`).
const IID_IPDFDOCUMENTSTATICS: Guid = guid(
    0x433a_0b5f,
    0xc007,
    0x4788,
    [0x90, 0xf2, 0x08, 0x14, 0x3d, 0x92, 0x25, 0x99],
);
/// `IPdfPageRenderOptions` (`windows.data.pdf.h`).
const IID_IPDFPAGERENDEROPTIONS: Guid = guid(
    0x3c98_056f,
    0xb7cf,
    0x4c29,
    [0x9a, 0x04, 0x52, 0xd9, 0x02, 0x67, 0xf4, 0x25],
);
/// `IAsyncInfo` (`asyncinfo.h`).
const IID_IASYNCINFO: Guid = guid(
    0x0000_0036,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);
/// `IStream` (`objidlbase.h`).
const IID_ISTREAM: Guid = guid(
    0x0000_000c,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

/// `Windows.Foundation.Size` : deux `FLOAT`.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct SizeF {
    width: f32,
    height: f32,
}

/// Une référence COM, rendue (`Release`, rang 2) à la fin.
struct Com(*mut c_void);

impl Com {
    fn new(raw: *mut c_void) -> Option<Com> {
        (!raw.is_null()).then_some(Com(raw))
    }

    /// La méthode de rang `index` dans la table de l'objet.
    ///
    /// # Safety
    /// `F` doit être la signature exacte (`extern "system"`, objet en premier
    /// argument) de la méthode de ce rang pour l'interface que tient `self`.
    unsafe fn method<F: Copy>(&self, index: usize) -> F {
        // SAFETY: `self.0` est une interface COM valide : son premier mot pointe
        // sa table de méthodes, qui a au moins `index + 1` entrées (exigé de
        // l'appelant). Un pointeur de fonction a la taille d'un `usize`.
        unsafe {
            let table = *self.0.cast::<*const usize>();
            std::mem::transmute_copy::<usize, F>(&*table.add(index))
        }
    }

    /// `QueryInterface` (rang 0).
    fn query(&self, iid: &Guid) -> Option<Com> {
        let mut out: *mut c_void = null_mut();
        // SAFETY: rang 0 de toute interface COM : QueryInterface(this, riid, ppv).
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
                self.method(0);
            f(self.0, iid, &mut out)
        };
        if hr < 0 { None } else { Com::new(out) }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: rang 2 de toute interface COM : Release(this). Une référence
        // possédée, rendue une fois.
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> u32 = self.method(2);
            f(self.0);
        }
    }
}

/// Une chaîne WinRT (`HSTRING`), libérée à la fin.
struct HStr(HString);

impl HStr {
    fn new(text: &str) -> Option<HStr> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut out: HString = null_mut();
        // SAFETY: `wide` vit pendant l'appel et sa longueur exacte est passée.
        let hr = unsafe { WindowsCreateString(wide.as_ptr(), wide.len() as u32, &mut out) };
        (hr >= 0).then_some(HStr(out))
    }
}

impl Drop for HStr {
    fn drop(&mut self) {
        // SAFETY: chaîne créée par `WindowsCreateString`, détruite une fois.
        unsafe { WindowsDeleteString(self.0) };
    }
}

/// COM « multithread » pour ce thread, le temps d'un rendu.
struct MtaScope(bool);

impl MtaScope {
    fn new() -> MtaScope {
        // SAFETY: argument réservé nul. Comme pour `ComScope`, seul un succès
        // (0 ou 1) demande un `CoUninitialize`.
        let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
        MtaScope(hr >= 0)
    }
}

impl Drop for MtaScope {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: équilibre le `CoInitializeEx` réussi de `new`.
            unsafe { CoUninitialize() };
        }
    }
}

/// Attend la fin d'une opération asynchrone WinRT (`IAsyncOperation` ou
/// `IAsyncAction`). Faux si elle échoue, est annulée ou dépasse le délai.
fn wait_async(operation: &Com) -> bool {
    let Some(info) = operation.query(&IID_IASYNCINFO) else {
        return false;
    };
    let started = std::time::Instant::now();
    loop {
        let mut status = ASYNC_STARTED;
        // SAFETY: `IAsyncInfo`, rang 7 : get_Status(this, AsyncStatus*).
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 = info.method(7);
            f(info.0, &mut status)
        };
        if hr < 0 {
            return false;
        }
        if status != ASYNC_STARTED {
            return status == ASYNC_COMPLETED;
        }
        if started.elapsed() > PDF_TIMEOUT {
            // SAFETY: `IAsyncInfo`, rang 9 : Cancel(this).
            unsafe {
                let f: unsafe extern "system" fn(*mut c_void) -> i32 = info.method(9);
                f(info.0);
            }
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Une page de PDF rendue.
pub struct PdfRender {
    /// Image PNG, telle que Windows l'encode.
    pub png: Vec<u8>,
    pub page_count: u32,
}

/// Rend la page `page` (à partir de 0) de `path` en PNG, dans un carré de
/// `size` pixels au plus. `None` : pas un PDF lisible (abîmé, protégé par un
/// mot de passe, page absente), ou trop long.
pub fn pdf_page(path: &Path, page: u32, size: u32) -> Option<PdfRender> {
    render_pdf_page(path, page, size.clamp(16, MAX_THUMBNAIL * 2))
}

/// Grand côté maximal d'une page rendue pour l'OCR : environ 300 points par
/// pouce pour une page A4 (2 480 × 3 508 pixels).
pub const MAX_OCR_RENDER: u32 = 3_500;

/// Rend une page pour l'OCR (jalon 20), quand son image est dans un encodage
/// qu'IndexFiles ne décode pas (CCITT, JBIG2…) : c'est le moteur PDF de
/// Windows qui la décode, **dans le processus**. Grand côté : `size` pixels,
/// au plus [`MAX_OCR_RENDER`].
pub fn pdf_page_for_ocr(path: &Path, page: u32, size: u32) -> Option<PdfRender> {
    render_pdf_page(path, page, size.clamp(16, MAX_OCR_RENDER))
}

fn render_pdf_page(path: &Path, page: u32, size: u32) -> Option<PdfRender> {
    let _com = MtaScope::new();
    let wide = wide_nul(path.as_os_str());

    // Le fichier, en flux de lecture.
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `wide` est terminé par un zéro ; `raw` reçoit un IRandomAccessStream ou rien.
    let hr = unsafe {
        CreateRandomAccessStreamOnFile(
            wide.as_ptr(),
            FILE_ACCESS_READ,
            &IID_IRANDOMACCESSSTREAM,
            &mut raw,
        )
    };
    if hr < 0 {
        return None;
    }
    let input = Com::new(raw)?;

    // PdfDocument.LoadFromStreamAsync(stream).
    let class = HStr::new("Windows.Data.Pdf.PdfDocument")?;
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `class` est une HSTRING valide ; `raw` reçoit la fabrique statique.
    if unsafe { RoGetActivationFactory(class.0, &IID_IPDFDOCUMENTSTATICS, &mut raw) } < 0 {
        return None;
    }
    let statics = Com::new(raw)?;
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `IPdfDocumentStatics`, rang 8 :
    // LoadFromStreamAsync(this, IRandomAccessStream*, IAsyncOperation<PdfDocument>**).
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            statics.method(8);
        f(statics.0, input.0, &mut raw)
    };
    if hr < 0 {
        return None;
    }
    let loading = Com::new(raw)?;
    if !wait_async(&loading) {
        return None;
    }
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `IAsyncOperation<PdfDocument>`, rang 8 : GetResults(this, IPdfDocument**).
    if unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 = loading.method(8);
        f(loading.0, &mut raw)
    } < 0
    {
        return None;
    }
    let document = Com::new(raw)?;

    let mut page_count = 0u32;
    // SAFETY: `IPdfDocument`, rang 7 : get_PageCount(this, UINT32*).
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 = document.method(7);
        f(document.0, &mut page_count);
    }
    if page >= page_count {
        return None;
    }
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `IPdfDocument`, rang 6 : GetPage(this, UINT32, IPdfPage**).
    if unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 = document.method(6);
        f(document.0, page, &mut raw)
    } < 0
    {
        return None;
    }
    let pdf_page = Com::new(raw)?;

    // Taille de la page (en DIP) : le grand côté reçoit `size` pixels.
    let mut dims = SizeF::default();
    // SAFETY: `IPdfPage`, rang 10 : get_Size(this, Size*).
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut SizeF) -> i32 = pdf_page.method(10);
        f(pdf_page.0, &mut dims);
    }

    // Options : la largeur ou la hauteur de destination.
    let class = HStr::new("Windows.Data.Pdf.PdfPageRenderOptions")?;
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `class` est une HSTRING valide ; `raw` reçoit un IInspectable.
    if unsafe { RoActivateInstance(class.0, &mut raw) } < 0 {
        return None;
    }
    let options = Com::new(raw)?.query(&IID_IPDFPAGERENDEROPTIONS)?;
    let (rank, value) = if dims.height > dims.width {
        (11, size)
    } else {
        (9, size)
    };
    // SAFETY: `IPdfPageRenderOptions`, rang 9 : put_DestinationWidth(this, UINT32) ;
    // rang 11 : put_DestinationHeight(this, UINT32).
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u32) -> i32 = options.method(rank);
        f(options.0, value);
    }

    // Le flux de sortie, en mémoire.
    let class = HStr::new("Windows.Storage.Streams.InMemoryRandomAccessStream")?;
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `class` est une HSTRING valide ; `raw` reçoit un IInspectable.
    if unsafe { RoActivateInstance(class.0, &mut raw) } < 0 {
        return None;
    }
    let output = Com::new(raw)?.query(&IID_IRANDOMACCESSSTREAM)?;

    let mut raw: *mut c_void = null_mut();
    // SAFETY: `IPdfPage`, rang 7 : RenderWithOptionsToStreamAsync(this,
    // IRandomAccessStream*, IPdfPageRenderOptions*, IAsyncAction**).
    let hr = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            pdf_page.method(7);
        f(pdf_page.0, output.0, options.0, &mut raw)
    };
    if hr < 0 {
        return None;
    }
    let rendering = Com::new(raw)?;
    if !wait_async(&rendering) {
        return None;
    }

    // Relire le PNG écrit dans le flux.
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `output` est un IRandomAccessStream (un IUnknown) ; `raw` reçoit un IStream.
    if unsafe { CreateStreamOverRandomAccessStream(output.0, &IID_ISTREAM, &mut raw) } < 0 {
        return None;
    }
    let stream = Com::new(raw)?;
    // SAFETY: `IStream`, rang 5 : Seek(this, LARGE_INTEGER, DWORD origine, ULARGE_INTEGER*) ;
    // origine 0 = début du flux ; le pointeur de sortie peut être nul.
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, i64, u32, *mut u64) -> i32 = stream.method(5);
        f(stream.0, 0, 0, null_mut());
    }
    let mut png = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0u32;
        // SAFETY: `IStream` (ISequentialStream), rang 3 : Read(this, void*, ULONG,
        // ULONG*) ; `chunk` a la place de la longueur passée.
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut u32) -> i32 =
                stream.method(3);
            f(stream.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read)
        };
        if hr < 0 {
            return None;
        }
        if read == 0 {
            break;
        }
        png.extend_from_slice(&chunk[..read as usize]);
        if png.len() > 64 * 1024 * 1024 {
            return None;
        }
    }
    png.starts_with(b"\x89PNG")
        .then_some(PdfRender { png, page_count })
}

// ---------------------------------------------------------------------------
// Jalon 16 : trouver un programme installé pour l'utilisateur (Norl), par la
// liste « Applications installées » du registre :
// `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\<clé>`, valeurs
// `DisplayName` et `DisplayIcon` (ou `InstallLocation`). Lecture seule.
// ---------------------------------------------------------------------------

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(key: Handle, sub_key: *const u16, options: u32, sam: u32, result: *mut Handle) -> i32;
    fn RegEnumKeyExW(
        key: Handle,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        last_write: *mut c_void,
    ) -> i32;
    fn RegGetValueW(
        key: Handle,
        sub_key: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        data_len: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: Handle) -> i32;
}

/// `HKEY_CURRENT_USER` (`winreg.h`), une clé prédéfinie.
const HKEY_CURRENT_USER: Handle = 0x8000_0001_usize as Handle;
const KEY_READ: u32 = 0x2_0019;
/// `RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ` (avec expansion des variables).
const RRF_RT_SZ: u32 = 0x0000_0002 | 0x0000_0004;
const ERROR_SUCCESS: i32 = 0;
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

/// Une clé de registre ouverte, refermée à la fin.
struct RegKey(Handle);

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` vient d'un `RegOpenKeyExW` réussi ; fermé une fois.
        unsafe { RegCloseKey(self.0) };
    }
}

/// La valeur texte `value` de la sous-clé `sub_key` de `key`.
fn reg_string(key: &RegKey, sub_key: &[u16], value: &str) -> Option<String> {
    use std::os::windows::ffi::OsStringExt;
    let value = wide_nul(std::ffi::OsStr::new(value));
    let mut buffer = vec![0u16; 1024];
    let mut len = (buffer.len() * 2) as u32;
    // SAFETY: `sub_key` et `value` sont terminés par un zéro ; `buffer` vit
    // pendant l'appel et sa taille en octets est passée dans `len`.
    let status = unsafe {
        RegGetValueW(
            key.0,
            sub_key.as_ptr(),
            value.as_ptr(),
            RRF_RT_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let chars = (len as usize / 2).min(buffer.len());
    let end = buffer[..chars].iter().position(|&c| c == 0).unwrap_or(chars);
    std::ffi::OsString::from_wide(&buffer[..end]).into_string().ok()
}

/// Les programmes installés pour l'utilisateur : (nom affiché, icône, dossier).
pub fn installed_programs() -> Vec<(String, Option<String>, Option<String>)> {
    let path = wide_nul(std::ffi::OsStr::new(UNINSTALL_KEY));
    let mut raw = null_mut();
    // SAFETY: clé prédéfinie ; `path` est terminé par un zéro ; `raw` reçoit
    // une clé ouverte, refermée par `RegKey`.
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut raw) } != ERROR_SUCCESS {
        return Vec::new();
    }
    let key = RegKey(raw);
    let mut out = Vec::new();
    for index in 0..4096u32 {
        let mut name = vec![0u16; 256];
        let mut len = name.len() as u32;
        // SAFETY: `key` est ouverte ; `name` a la place de `len` caractères ;
        // les paramètres facultatifs sont nuls.
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                name.as_mut_ptr(),
                &mut len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        let mut sub = name[..len as usize].to_vec();
        sub.push(0);
        if let Some(display) = reg_string(&key, &sub, "DisplayName") {
            out.push((
                display,
                reg_string(&key, &sub, "DisplayIcon"),
                reg_string(&key, &sub, "InstallLocation"),
            ));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Jalon 18 : la Corbeille dans IndexFiles (`crate::recycle`). Le SID de
// l'utilisateur courant, pour ne lire que **sa** Corbeille
// (`X:\$Recycle.Bin\<SID>`), et la notification du shell après une
// restauration (l'Explorateur de Windows se met à jour).
//
// | Fonction                 | Rôle                                            |
// |--------------------------|-------------------------------------------------|
// | `OpenProcessToken`       | `advapi32` : le jeton du processus, en lecture  |
// | `GetTokenInformation`    | `advapi32` : l'utilisateur du jeton (son SID)   |
// | `ConvertSidToStringSidW` | `advapi32` : le SID en texte (`S-1-5-21-…`)     |
// | `LocalFree`              | `kernel32` : libérer ce texte                   |
// | `SHChangeNotify`         | `shell32` : prévenir le shell d'un renommage    |
// ---------------------------------------------------------------------------

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: Handle, desired_access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(
        token: Handle,
        class: u32,
        information: *mut c_void,
        length: u32,
        return_length: *mut u32,
    ) -> i32;
    fn ConvertSidToStringSidW(sid: *mut c_void, string_sid: *mut *mut u16) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHChangeNotify(event_id: i32, flags: u32, item1: *const c_void, item2: *const c_void);
}

const TOKEN_QUERY: u32 = 0x0008;
/// `TOKEN_INFORMATION_CLASS::TokenUser`.
const TOKEN_USER_CLASS: u32 = 1;
const SHCNE_RENAMEITEM: i32 = 0x0000_0001;
const SHCNE_RENAMEFOLDER: i32 = 0x0002_0000;
const SHCNE_UPDATEDIR: i32 = 0x0000_1000;
/// Les éléments sont des chemins UTF-16 terminés par un zéro.
const SHCNF_PATHW: u32 = 0x0005;

/// Le SID de l'utilisateur du processus, en texte (`S-1-5-21-…-1001`).
pub fn current_user_sid() -> Option<String> {
    use std::os::windows::ffi::OsStringExt;
    let mut raw = null_mut();
    // SAFETY: pseudo-handle du processus courant ; `raw` reçoit un jeton ouvert,
    // rangé tout de suite dans un `OwnedHandle` qui le refermera.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return None;
    }
    // SAFETY: `raw` est un handle valide que personne d'autre ne possède.
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    // `TOKEN_USER` commence par un pointeur vers le SID, rangé plus loin dans
    // le même tampon : des `u64` pour l'alignement d'un pointeur.
    let mut buffer = vec![0u64; 64];
    let mut len = 0u32;
    // SAFETY: `buffer` vit pendant l'appel et sa taille en octets est passée ;
    // `len` reçoit la taille écrite (ou nécessaire).
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TOKEN_USER_CLASS,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 8) as u32,
            &mut len,
        )
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: l'appel a réussi : le tampon commence par un `TOKEN_USER`, dont
    // le premier champ est le pointeur vers le SID (dans `buffer`, encore vivant).
    let sid = unsafe { *buffer.as_ptr().cast::<*mut c_void>() };
    let mut text: *mut u16 = null_mut();
    // SAFETY: `sid` est un SID valide (rendu par le système) ; `text` reçoit
    // une chaîne allouée par `LocalAlloc`, libérée plus bas.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 || text.is_null() {
        return None;
    }
    // SAFETY: `text` est terminé par un zéro (contrat de la fonction) ; on le
    // lit jusqu'au zéro, puis on le libère une seule fois.
    let sid = unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let value = std::ffi::OsString::from_wide(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        value
    };
    sid.into_string().ok()
}

/// Prévient le shell que `from` (dans la Corbeille) est devenu `to` : une
/// fenêtre de l'Explorateur ouverte sur la Corbeille ou sur le dossier
/// d'origine se met à jour, et l'icône de la Corbeille aussi.
pub fn notify_restored(from: &Path, to: &Path, is_dir: bool, bin: &Path) {
    let from = wide_nul(from.as_os_str());
    let to = wide_nul(to.as_os_str());
    let bin = wide_nul(bin.as_os_str());
    let event = if is_dir {
        SHCNE_RENAMEFOLDER
    } else {
        SHCNE_RENAMEITEM
    };
    // SAFETY: chemins UTF-16 terminés par un zéro, vivants pendant les appels ;
    // le shell les convertit avant de rendre la main (pas d'attente du
    // traitement : un shell occupé ne bloque pas la restauration).
    unsafe {
        SHChangeNotify(event, SHCNF_PATHW, from.as_ptr().cast(), to.as_ptr().cast());
        SHChangeNotify(
            SHCNE_UPDATEDIR,
            SHCNF_PATHW,
            bin.as_ptr().cast(),
            std::ptr::null(),
        );
    }
}

// ---------------------------------------------------------------------------
// Jalon 18 : le presse-papiers de Windows pour les fichiers (`CF_HDROP` et
// `Preferred DropEffect`). Les octets sont encodés et décodés en code sûr
// par `crate::clipboard` (d'où l'absence de `DragQueryFileW`) ; ici,
// seulement ouvrir, lire, écrire, vider.
// ---------------------------------------------------------------------------

#[link(name = "user32")]
unsafe extern "system" {
    fn OpenClipboard(owner: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, memory: Handle) -> Handle;
    fn GetClipboardData(format: u32) -> Handle;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
    fn GetClipboardSequenceNumber() -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    fn GlobalLock(memory: Handle) -> *mut c_void;
    fn GlobalUnlock(memory: Handle) -> i32;
    fn GlobalSize(memory: Handle) -> usize;
    fn GlobalFree(memory: Handle) -> Handle;
}

/// `CF_HDROP` (`winuser.h`).
const CF_HDROP: u32 = 15;
/// Exigé pour les données du presse-papiers : un bloc « déplaçable ».
const GMEM_MOVEABLE: u32 = 0x0002;
/// Un autre programme tient le presse-papiers : tant d'essais, espacés de
/// tant de millisecondes (une demi-seconde en tout, au pire).
const CLIPBOARD_TRIES: u32 = 10;
const CLIPBOARD_PAUSE_MS: u64 = 50;

/// Le presse-papiers ouvert ; refermé à la fin, même en cas d'erreur.
struct OpenedClipboard;

impl OpenedClipboard {
    fn open(owner: Handle) -> io::Result<Self> {
        for attempt in 0..CLIPBOARD_TRIES {
            // SAFETY: `owner` est nul ou une fenêtre du processus ; l'appel
            // ne lit aucune mémoire de notre part.
            if unsafe { OpenClipboard(owner) } != 0 {
                return Ok(Self);
            }
            if attempt + 1 < CLIPBOARD_TRIES {
                std::thread::sleep(std::time::Duration::from_millis(CLIPBOARD_PAUSE_MS));
            }
        }
        Err(io::Error::other(
            "le presse-papiers de Windows est occupé par un autre programme, réessaie dans un instant",
        ))
    }
}

impl Drop for OpenedClipboard {
    fn drop(&mut self) {
        // SAFETY: ouvert par `open` dans ce thread, refermé une seule fois.
        unsafe { CloseClipboard() };
    }
}

/// Le numéro du format `Preferred DropEffect` (le même pour tous les
/// programmes de la session).
fn preferred_drop_effect_format() -> io::Result<u32> {
    let name = wide_nul(std::ffi::OsStr::new(crate::clipboard::PREFERRED_DROP_EFFECT));
    // SAFETY: `name` est terminé par un zéro et vit pendant l'appel.
    let format = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
    if format == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(format)
}

/// Pose `bytes` dans le presse-papiers (déjà ouvert et vidé) sous `format`.
fn set_clipboard_bytes(_open: &OpenedClipboard, format: u32, bytes: &[u8]) -> io::Result<()> {
    // SAFETY: allocation simple ; le résultat est vérifié.
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) };
    if memory.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `memory` vient d'être alloué avec au moins `bytes.len()`
    // octets ; verrouillé, il donne une adresse valide jusqu'à `GlobalUnlock`.
    let pointer = unsafe { GlobalLock(memory) };
    if pointer.is_null() {
        let error = io::Error::last_os_error();
        // SAFETY: `memory` est à nous (pas encore donné au presse-papiers).
        unsafe { GlobalFree(memory) };
        return Err(error);
    }
    // SAFETY: `pointer` désigne au moins `bytes.len()` octets à nous, qui ne
    // chevauchent pas `bytes` ; puis on déverrouille.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
        GlobalUnlock(memory);
    }
    // SAFETY: le presse-papiers est ouvert (`_open`) et vidé par nous ;
    // `memory` est un bloc déplaçable déverrouillé. En cas de réussite, il
    // appartient au système : on ne le libère surtout pas.
    if unsafe { SetClipboardData(format, memory) }.is_null() {
        let error = io::Error::last_os_error();
        // SAFETY: refusé par le système, le bloc est resté à nous.
        unsafe { GlobalFree(memory) };
        return Err(error);
    }
    Ok(())
}

/// Copie des octets du presse-papiers (ouvert) sous `format`, s'il y en a.
/// Le handle reste au presse-papiers : ni libéré ni gardé.
fn get_clipboard_bytes(_open: &OpenedClipboard, format: u32) -> Option<Vec<u8>> {
    // SAFETY: le presse-papiers est ouvert (`_open`) ; le handle rendu
    // appartient au presse-papiers et n'est utilisé que pendant qu'il l'est.
    let memory = unsafe { GetClipboardData(format) };
    if memory.is_null() {
        return None;
    }
    // SAFETY: `memory` est un bloc global valide tant que le presse-papiers
    // est ouvert.
    let size = unsafe { GlobalSize(memory) };
    // SAFETY: idem ; verrouillé, il donne l'adresse de ses `size` octets.
    let pointer = unsafe { GlobalLock(memory) };
    if pointer.is_null() {
        return None;
    }
    // SAFETY: `pointer` désigne `size` octets lisibles jusqu'à `GlobalUnlock` ;
    // on les copie avant de déverrouiller.
    let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec() };
    // SAFETY: verrouillé juste au-dessus.
    unsafe { GlobalUnlock(memory) };
    Some(bytes)
}

/// Le numéro de version du presse-papiers ; ne l'ouvre pas.
pub fn clipboard_sequence() -> u32 {
    // SAFETY: sans paramètre ni mémoire.
    unsafe { GetClipboardSequenceNumber() }
}

/// Des fichiers (`CF_HDROP`) dans le presse-papiers ? Ne l'ouvre pas.
pub fn clipboard_has_files() -> bool {
    // SAFETY: sans mémoire ; permis presse-papiers fermé.
    unsafe { IsClipboardFormatAvailable(CF_HDROP) != 0 }
}

/// Remplace le presse-papiers par `drop` (`CF_HDROP`) et `effect`
/// (`Preferred DropEffect`). `owner` : la fenêtre propriétaire (`HWND`), ou
/// aucune. Rend le numéro de version après l'écriture (lu presse-papiers
/// fermé : il avance à chaque format posé).
pub fn clipboard_write_files(owner: Option<isize>, drop: &[u8], effect: &[u8]) -> io::Result<u32> {
    let format = preferred_drop_effect_format()?;
    {
        let open = OpenedClipboard::open(owner.unwrap_or(0) as Handle)?;
        // SAFETY: le presse-papiers est ouvert (`open`).
        if unsafe { EmptyClipboard() } == 0 {
            return Err(io::Error::last_os_error());
        }
        set_clipboard_bytes(&open, CF_HDROP, drop)?;
        set_clipboard_bytes(&open, format, effect)?;
    }
    Ok(clipboard_sequence())
}

/// Les octets d'un `CF_HDROP` et de son `Preferred DropEffect` (absent : `None`).
pub type RawClipboardFiles = (Vec<u8>, Option<Vec<u8>>);

/// Le numéro de version et, s'il y a des fichiers, leurs octets.
pub fn clipboard_read_files() -> io::Result<(u32, Option<RawClipboardFiles>)> {
    if !clipboard_has_files() {
        return Ok((clipboard_sequence(), None));
    }
    let format = preferred_drop_effect_format()?;
    let open = OpenedClipboard::open(null_mut())?;
    let seq = clipboard_sequence();
    let Some(drop) = get_clipboard_bytes(&open, CF_HDROP) else {
        return Ok((seq, None));
    };
    let effect = get_clipboard_bytes(&open, format);
    Ok((seq, Some((drop, effect))))
}

/// Vide le presse-papiers si sa version est toujours `seq`, vérifié une
/// fois ouvert : personne ne peut y écrire entre-temps.
pub fn clipboard_clear_if(seq: u32) -> io::Result<bool> {
    if clipboard_sequence() != seq {
        return Ok(false);
    }
    let _open = OpenedClipboard::open(null_mut())?;
    if clipboard_sequence() != seq {
        return Ok(false);
    }
    // SAFETY: le presse-papiers est ouvert (`_open`).
    if unsafe { EmptyClipboard() } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// Jalon 19 : retourner une image à l'envers avant l'OCR (GDI+).
// ---------------------------------------------------------------------------

/// `GdiplusStartupInput` : version 1, pas de fonction de débogage.
#[repr(C)]
struct GdiplusStartupInput {
    version: u32,
    debug_callback: *const c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

/// `RotateFlipType::Rotate180FlipNone`.
const ROTATE_180: i32 = 2;

/// L'encodeur PNG de GDI+ : `{557CF406-1A04-11D3-9A73-0000F81EF32E}`.
const PNG_ENCODER: Guid = guid(
    0x557C_F406,
    0x1A04,
    0x11D3,
    [0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E],
);

#[link(name = "gdiplus")]
unsafe extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const GdiplusStartupInput, output: *mut c_void) -> i32;

    fn GdiplusShutdown(token: usize);

    fn GdipCreateBitmapFromFile(file: *const u16, bitmap: *mut *mut c_void) -> i32;

    fn GdipImageRotateFlip(image: *mut c_void, kind: i32) -> i32;

    fn GdipSaveImageToFile(
        image: *mut c_void,
        file: *const u16,
        encoder: *const Guid,
        params: *const c_void,
    ) -> i32;

    fn GdipDisposeImage(image: *mut c_void) -> i32;
}

/// GDI+ démarré pour la durée d'un appel, arrêté à la fin.
struct GdiPlus(usize);

impl GdiPlus {
    fn start() -> Option<GdiPlus> {
        let input = GdiplusStartupInput {
            version: 1,
            debug_callback: std::ptr::null(),
            suppress_background_thread: 0,
            suppress_external_codecs: 0,
        };
        let mut token = 0usize;
        // SAFETY: `input` est une structure `GdiplusStartupInput` valide (version
        // 1, sans fonction de rappel) ; `output` peut être nul puisque
        // `SuppressBackgroundThread` vaut FALSE (documentation de
        // `GdiplusStartup`) ; `token` est un emplacement valide.
        let status = unsafe { GdiplusStartup(&mut token, &input, null_mut()) };
        (status == 0).then_some(GdiPlus(token))
    }
}

impl Drop for GdiPlus {
    fn drop(&mut self) {
        // SAFETY: le jeton vient d'un `GdiplusStartup` réussi, et toutes les
        // images créées depuis ont été libérées (elles ne survivent pas à
        // `rotate_image_180`).
        unsafe { GdiplusShutdown(self.0) }
    }
}

/// Retourne l'image `input` (PNG, JPEG, TIFF, BMP, GIF) de 180° et l'écrit en
/// PNG dans `output`. `false` si GDI+ ne sait pas la lire.
///
/// Le décodage se fait **dans le processus**, contrairement à l'OCR (voir
/// `extract/ocr.rs`) : il n'est donc demandé que pour une image déjà passée à
/// Tesseract, mal lue, et que Tesseract lui-même juge à l'envers.
pub fn rotate_image_180(input: &Path, output: &Path) -> bool {
    let Some(_gdi) = GdiPlus::start() else {
        return false;
    };
    let source = wide_nul(input.as_os_str());
    let target = wide_nul(output.as_os_str());
    let mut image: *mut c_void = null_mut();
    // SAFETY: `source` est un chemin UTF-16 terminé par un zéro, `image` un
    // emplacement valide ; GDI+ est démarré (`_gdi`).
    if unsafe { GdipCreateBitmapFromFile(source.as_ptr(), &mut image) } != 0 || image.is_null() {
        return false;
    }
    // SAFETY: `image` est une image GDI+ valide, libérée une seule fois à la
    // fin ; `target` est terminé par un zéro et `PNG_ENCODER` est l'identifiant
    // de l'encodeur PNG intégré ; pas de paramètres d'encodage (nul permis).
    unsafe {
        let ok = GdipImageRotateFlip(image, ROTATE_180) == 0
            && GdipSaveImageToFile(image, target.as_ptr(), &PNG_ENCODER, std::ptr::null()) == 0;
        GdipDisposeImage(image);
        ok
    }
}
