//! Appels à l'API Windows, écrits à la main (jalon 5).
//!
//! C'est **le seul module du projet qui contient du code `unsafe`** : la
//! crate est compilée avec `#![deny(unsafe_code)]`, et seul ce fichier en est
//! exempté. Chaque bloc `unsafe` porte un commentaire `SAFETY` qui dit
//! pourquoi l'appel est correct.
//!
//! Sept fonctions de `kernel32.dll` suffisent, déclarées ci-dessous avec les
//! types exacts de la documentation Microsoft (`HANDLE` = pointeur,
//! `DWORD` = `u32`, `BOOL` = `i32`) :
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

    /// Attend le prochain lot de changements dans le dossier et ses
    /// sous-dossiers, et l'écrit dans `buffer`. Renvoie le nombre d'octets
    /// écrits ; 0 signifie que le tampon a débordé (il faut tout reparcourir).
    pub fn read_changes(&self, buffer: &mut [u32]) -> io::Result<usize> {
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
                1,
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
