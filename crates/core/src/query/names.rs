//! Recherche par **nom** de fichier (jalon 10) : l'explorateur montre, à côté
//! des passages trouvés dans le contenu, les documents dont le nom contient
//! les mots tapés (`td3` trouve `TD3_correction.pdf`).
//!
//! Pas d'index de plus : on parcourt les chemins des documents, déjà en
//! mémoire. Sur 65 000 documents, un passage coûte quelques millisecondes ;
//! l'interface ne cherche qu'après une courte pause de la frappe.

use std::path::Path;

use crate::analysis::normalize::{fold_accents, lowercase, lowercase_into};
use crate::index::{DocId, IndexRead};

use super::in_scope;

/// Les mots d'une requête, pour la recherche par nom : minuscules sans
/// accents. La syntaxe de la recherche plein texte est ignorée : guillemets
/// et `~` retirés, `OR`/`AND` sautés, mots exclus (`-brouillon`) sautés.
pub fn words(input: &str) -> Vec<String> {
    input
        .split_whitespace()
        .filter(|w| !matches!(*w, "OR" | "AND" | "|") && !w.starts_with('-'))
        .map(|w| fold_accents(&lowercase(&w.replace(['"', '~'], ""))))
        .filter(|w| !w.is_empty())
        .collect()
}

/// Les documents (de `scope` et ses sous-dossiers, si donné) dont le **nom**
/// contient tous les mots de `input`, sans tenir compte de la casse ni des
/// accents. Au plus `limit`, avec le nombre total.
///
/// Ordre : les noms qui **commencent** par le premier mot d'abord, puis les
/// plus courts (les plus proches de ce qui est tapé), puis par chemin.
pub fn by_name(
    index: &impl IndexRead,
    input: &str,
    scope: Option<&Path>,
    limit: usize,
) -> (Vec<DocId>, usize) {
    // Les filtres `type:` et `modifié:` s'appliquent aussi aux noms (jalon 11) ;
    // un filtre mal écrit ne donne rien ici (la recherche par contenu dit pourquoi).
    let Ok((rest, filters)) = super::filter::split(input) else {
        return (Vec::new(), 0);
    };
    let words = words(&rest);
    if words.is_empty() {
        return (Vec::new(), 0);
    }
    let mut found: Vec<(bool, usize, DocId)> = Vec::new();
    // Un seul tampon pour tous les noms : un nom ASCII (le cas courant) est
    // mis en minuscules sans allocation, et n'a pas d'accents à retirer.
    let mut lower = String::new();
    let mut folded;
    for doc in 0..index.doc_count() {
        let path = &index.doc(doc).path;
        if scope.is_some_and(|s| !in_scope(path, s)) || !filters.matches(index.doc(doc)) {
            continue;
        }
        let Some(name) = path.file_name() else { continue };
        lowercase_into(&name.to_string_lossy(), &mut lower);
        let name: &str = if lower.is_ascii() {
            &lower
        } else {
            folded = fold_accents(&lower);
            &folded
        };
        if words.iter().all(|w| name.contains(w.as_str())) {
            found.push((!name.starts_with(words[0].as_str()), name.chars().count(), doc));
        }
    }
    let total = found.len();
    found.sort_by(|a, b| {
        (a.0, a.1)
            .cmp(&(b.0, b.1))
            .then_with(|| index.doc(a.2).path.cmp(&index.doc(b.2).path))
    });
    found.truncate(limit);
    (found.into_iter().map(|(_, _, doc)| doc).collect(), total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::text::from_string;
    use crate::index::{FileStamp, InMemoryIndex};
    use std::path::PathBuf;

    fn index(paths: &[&str]) -> InMemoryIndex {
        let mut index = InMemoryIndex::new();
        for path in paths {
            index.add_document(
                PathBuf::from(path),
                FileStamp::default(),
                &from_string("texte".into()),
            );
        }
        index
    }

    #[test]
    fn mots_de_la_requete() {
        assert_eq!(
            words("TD3 \"Écoulement\" fourier~ -brouillon OR x"),
            ["td3", "ecoulement", "fourier", "x"]
        );
        assert!(words("  -a OR ").is_empty());
    }

    #[test]
    fn par_nom_dans_un_dossier() {
        let index = index(&[
            r"C:\Cours\Maths\TD3_correction.pdf",
            r"C:\Cours\Maths\Ancien td3.pdf",
            r"C:\Cours\Physique\td3.txt",
            r"C:\Cours\Maths\Écoulement.md",
            r"C:\Cours\Maths2\td3.pdf",
        ]);
        let names = |input: &str, scope: Option<&str>| {
            let (docs, total) = by_name(&index, input, scope.map(Path::new), 10);
            let names: Vec<String> = docs
                .iter()
                .map(|&d| {
                    index
                        .doc(d)
                        .path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            (names, total)
        };
        // `Maths` ne contient pas `Maths2` ; les noms qui commencent par
        // « td3 » d'abord.
        let (found, total) = names("TD3", Some(r"C:\Cours\Maths"));
        assert_eq!(found, ["TD3_correction.pdf", "Ancien td3.pdf"]);
        assert_eq!(total, 2);
        let (found, _) = names("td3", Some(r"c:\cours\"));
        assert_eq!(
            found,
            ["td3.pdf", "td3.txt", "TD3_correction.pdf", "Ancien td3.pdf"]
        );
        assert_eq!(names("ecoulement", None).0, ["Écoulement.md"]);
        assert_eq!(names("td3 correction", None).0, ["TD3_correction.pdf"]);
        assert_eq!(names("", None).1, 0);
    }
}
