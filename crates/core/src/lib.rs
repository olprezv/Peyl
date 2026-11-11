//! IndexFiles : cœur du moteur de recherche personnel.
//!
//! Tout ce qui touche à l'indexation (analyse du texte, index inversé, requêtes)
//! est écrit dans cette crate, sans moteur de recherche externe. Les seules
//! dépendances servent à lire des formats de fichiers et à parcourir le disque.

pub mod analysis;
pub mod extract;
pub mod location;
