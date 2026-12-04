//! Fichiers **au contenu identique** dans un dossier (jalon 23), pour la
//! carte Téléchargements de l'accueil : « 3 fichiers identiques à un autre ».
//!
//! Le jalon 22 ne repérait que les copies d'un même **nom** (« x (1).pdf »),
//! sans lire leur contenu : elles pouvaient différer, d'où « Voir » seulement.
//! Ici, deux fichiers sont déclarés identiques seulement après une
//! comparaison **octet par octet** ; on peut alors proposer la Corbeille
//! (toujours après la confirmation habituelle, et en gardant un exemplaire).
//!
//! # Lire le moins possible
//!
//! 1. Seuls les fichiers **de même taille** peuvent être identiques : la
//!    taille vient de la liste du dossier, sans rien lire.
//! 2. Parmi eux, une empreinte (CRC-32) des 64 premiers Ko écarte presque
//!    tous les faux candidats (deux PDF de même taille diffèrent dès l'en-tête
//!    ou presque).
//! 3. Les fichiers qui restent sont comparés octet par octet, par blocs de
//!    64 Ko : on s'arrête à la première différence.
//!
//! Une empreinte, même complète, ne prouve pas l'égalité (collisions) : elle
//! ne sert qu'à écarter.
//!
//! # Mémoire des verdicts, budget de lecture
//!
//! L'accueil relit Téléchargements toutes les 30 s. Le [`Finder`] garde les
//! empreintes et les verdicts, indexés par (chemin, taille, date de
//! modification) : un fichier inchangé n'est jamais relu. Chaque appel lit
//! au plus [`Limits::budget`] octets ; au-delà, le résultat est marqué
//! `partial` et l'appel suivant reprend où celui-ci s'est arrêté (les verdicts
//! déjà obtenus sont gardés). Un fichier de plus de [`Limits::max_file`]
//! n'est jamais lu (deux images disque de 4 Go ne valent pas 8 Go de
//! lecture pour la carte d'accueil).
//!
//! Ce module ne lit que ce qu'on lui donne : l'appelant écarte les fichiers
//! « dans le nuage » (les lire les téléchargerait), les téléchargements en
//! cours et ce qui vient d'être modifié.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::store::crc32;

/// Un fichier candidat, tel que le donne la liste du dossier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub path: PathBuf,
    pub size: u64,
    pub modified_ns: u64,
    /// Date de création sur ce disque (l'arrivée) ; 0 si inconnue.
    pub created_ns: u64,
}

/// Un groupe de fichiers identiques : celui qu'on garde et les autres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub keep: PathBuf,
    pub copies: Vec<PathBuf>,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Found {
    pub groups: Vec<Group>,
    /// Le budget de lecture a été atteint : d'autres groupes peuvent exister
    /// (l'appel suivant continue).
    pub partial: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Octets lus au plus par appel.
    pub budget: u64,
    /// Un fichier plus gros n'est jamais lu.
    pub max_file: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            budget: 256 << 20,
            max_file: 1 << 30,
        }
    }
}

/// Extensions d'un téléchargement pas encore fini (Chrome, Edge, Norl,
/// Firefox, Opera, Safari…) : jamais lus, ils changent encore.
const PARTIAL: &[&str] = &["crdownload", "part", "partial", "download", "opdownload", "tmp"];

/// Un fichier modifié depuis moins longtemps est peut-être encore en écriture.
const SETTLE_NS: u64 = 10_000_000_000;

/// Les fichiers de `dir` (sans les sous-dossiers) qui peuvent être comparés :
/// ni dossiers, ni liens, ni téléchargements en cours, ni fichiers modifiés
/// dans les 10 dernières secondes, ni fichiers « dans le nuage » (les lire
/// les téléchargerait). `now_ns` : maintenant, en nanosecondes depuis 1970.
pub fn candidates_in(dir: &Path, now_ns: u64) -> io::Result<Vec<Candidate>> {
    let listing = crate::browse::list_dir(dir)?;
    Ok(listing
        .entries
        .into_iter()
        .filter(|e| e.kind == crate::browse::EntryKind::File && !e.link && e.size > 0)
        .filter(|e| {
            let ext = e.path.extension().map(|x| x.to_string_lossy().to_lowercase());
            !ext.is_some_and(|x| PARTIAL.contains(&x.as_str()))
        })
        .filter(|e| e.modified_ns.saturating_add(SETTLE_NS) <= now_ns)
        .filter(|e| !crate::icons::cloud_only(&e.path))
        .map(|e| Candidate {
            path: e.path,
            size: e.size,
            modified_ns: e.modified_ns,
            created_ns: e.created_ns,
        })
        .collect())
}

/// Taille de l'en-tête dont on prend l'empreinte, et des blocs comparés.
const HEAD: usize = 64 * 1024;

type Key = (PathBuf, u64, u64);

fn key(c: &Candidate) -> Key {
    (c.path.clone(), c.size, c.modified_ns)
}

/// Cherche les fichiers identiques, en gardant ses empreintes et verdicts
/// d'un appel à l'autre (voir le module).
#[derive(Debug, Default)]
pub struct Finder {
    heads: HashMap<Key, u32>,
    /// Verdicts de comparaison complète, clé ordonnée (a < b).
    same: HashMap<(Key, Key), bool>,
}

impl Finder {
    pub fn new() -> Finder {
        Finder::default()
    }

    /// Les groupes de fichiers identiques parmi `candidates`.
    pub fn find(&mut self, candidates: &[Candidate], limits: Limits) -> Found {
        let mut spent = 0u64;
        let mut partial = false;
        // Oublie ce qui ne concerne plus aucun candidat (fichiers supprimés,
        // modifiés) : la mémoire reste à la taille du dossier.
        let alive: std::collections::HashSet<Key> = candidates.iter().map(key).collect();
        self.heads.retain(|k, _| alive.contains(k));
        self.same
            .retain(|(a, b), _| alive.contains(a) && alive.contains(b));

        let mut by_size: HashMap<u64, Vec<&Candidate>> = HashMap::new();
        for c in candidates {
            if c.size > 0 && c.size <= limits.max_file {
                by_size.entry(c.size).or_default().push(c);
            }
        }
        let mut sizes: Vec<u64> = by_size
            .iter()
            .filter(|(_, list)| list.len() > 1)
            .map(|(&s, _)| s)
            .collect();
        // Les petits d'abord : beaucoup de verdicts pour peu de lecture.
        sizes.sort_unstable();

        let mut groups = Vec::new();
        'sizes: for size in sizes {
            let mut list = by_size.remove(&size).unwrap_or_default();
            list.sort_by(|a, b| a.path.cmp(&b.path));
            // Empreinte de l'en-tête.
            let mut by_head: HashMap<u32, Vec<&Candidate>> = HashMap::new();
            for c in list {
                let k = key(c);
                let head = match self.heads.get(&k) {
                    Some(&h) => h,
                    None => {
                        let cost = size.min(HEAD as u64);
                        if spent + cost > limits.budget {
                            partial = true;
                            break 'sizes;
                        }
                        spent += cost;
                        match head_crc(&c.path) {
                            Ok(h) => {
                                self.heads.insert(k, h);
                                h
                            }
                            // Illisible (verrouillé, supprimé entre-temps) : écarté.
                            Err(_) => continue,
                        }
                    }
                };
                by_head.entry(head).or_default().push(c);
            }
            let mut heads: Vec<Vec<&Candidate>> = by_head.into_values().filter(|l| l.len() > 1).collect();
            heads.sort_by(|a, b| a[0].path.cmp(&b[0].path));
            for mut rest in heads {
                // Classes d'équivalence : chaque fichier est comparé au
                // premier de chaque classe déjà formée.
                let mut classes: Vec<Vec<&Candidate>> = Vec::new();
                while let Some(c) = (!rest.is_empty()).then(|| rest.remove(0)) {
                    let mut placed = false;
                    for class in &mut classes {
                        match self.verdict(class[0], c, size, limits.budget, &mut spent) {
                            Some(true) => {
                                class.push(c);
                                placed = true;
                                break;
                            }
                            Some(false) => {}
                            None => {
                                partial = true;
                                // Budget épuisé : les classes déjà sûres comptent.
                                classes.retain(|cl| cl.len() > 1);
                                groups.extend(classes.into_iter().map(|cl| group_of(&cl, size)));
                                break 'sizes;
                            }
                        }
                    }
                    if !placed {
                        classes.push(vec![c]);
                    }
                }
                groups.extend(
                    classes
                        .into_iter()
                        .filter(|cl| cl.len() > 1)
                        .map(|cl| group_of(&cl, size)),
                );
            }
        }
        groups.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.keep.cmp(&b.keep)));
        Found { groups, partial }
    }

    /// `a` et `b` (même taille) sont-ils identiques ? `None` : pas assez de
    /// budget pour le savoir. Une erreur de lecture vaut « différents ».
    fn verdict(
        &mut self,
        a: &Candidate,
        b: &Candidate,
        size: u64,
        budget: u64,
        spent: &mut u64,
    ) -> Option<bool> {
        let (ka, kb) = (key(a), key(b));
        let pair = if ka <= kb { (ka, kb) } else { (kb, ka) };
        if let Some(&v) = self.same.get(&pair) {
            return Some(v);
        }
        // Au pire, les deux fichiers en entier.
        let cost = size.saturating_mul(2);
        if *spent + cost > budget {
            return None;
        }
        let (equal, read) = same_bytes(&a.path, &b.path).unwrap_or((false, 0));
        *spent += read;
        self.same.insert(pair, equal);
        Some(equal)
    }
}

fn head_crc(path: &Path) -> io::Result<u32> {
    let mut buf = vec![0u8; HEAD];
    let n = read_full(&mut File::open(path)?, &mut buf)?;
    Ok(crc32(&buf[..n]))
}

/// Lit jusqu'à remplir `buf` ou atteindre la fin.
fn read_full(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut done = 0;
    while done < buf.len() {
        match file.read(&mut buf[done..])? {
            0 => break,
            n => done += n,
        }
    }
    Ok(done)
}

/// Compare deux fichiers octet par octet ; renvoie aussi les octets lus.
fn same_bytes(a: &Path, b: &Path) -> io::Result<(bool, u64)> {
    let (mut fa, mut fb) = (File::open(a)?, File::open(b)?);
    let (mut ba, mut bb) = (vec![0u8; HEAD], vec![0u8; HEAD]);
    let mut read = 0u64;
    loop {
        let na = read_full(&mut fa, &mut ba)?;
        let nb = read_full(&mut fb, &mut bb)?;
        read += (na + nb) as u64;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok((false, read));
        }
        if na == 0 {
            return Ok((true, read));
        }
    }
}

/// « Rapport (2).pdf » : une copie numérotée par un navigateur.
fn numbered_copy(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(open) = stem.strip_suffix(')').and_then(|s| s.rfind(" (").map(|i| (s, i))) else {
        return false;
    };
    let (s, i) = open;
    let digits = &s[i + 2..];
    i > 0 && (1..=3).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Le groupe d'une classe : on garde le nom d'origine (pas « x (1) ») s'il y
/// en a un, sinon le premier arrivé, puis le nom le plus court.
fn group_of(class: &[&Candidate], size: u64) -> Group {
    let mut sorted: Vec<&Candidate> = class.to_vec();
    sorted.sort_by(|a, b| {
        let arrived = |c: &Candidate| {
            if c.created_ns > 0 {
                c.created_ns
            } else {
                c.modified_ns
            }
        };
        numbered_copy(&a.path)
            .cmp(&numbered_copy(&b.path))
            .then_with(|| arrived(a).cmp(&arrived(b)))
            .then_with(|| a.path.as_os_str().len().cmp(&b.path.as_os_str().len()))
            .then_with(|| a.path.cmp(&b.path))
    });
    Group {
        keep: sorted[0].path.clone(),
        copies: sorted[1..].iter().map(|c| c.path.clone()).collect(),
        size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("indexfiles-doublons-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(d: &Path, name: &str, bytes: &[u8], created: u64) -> Candidate {
        let path = d.join(name);
        fs::write(&path, bytes).unwrap();
        Candidate {
            path,
            size: bytes.len() as u64,
            modified_ns: 1,
            created_ns: created,
        }
    }

    #[test]
    fn candidats_d_un_dossier() {
        let d = dir("candidats");
        fs::write(d.join("fini.pdf"), b"abc").unwrap();
        fs::write(d.join("film.mp4.crdownload"), b"abc").unwrap();
        fs::write(d.join("vide.txt"), b"").unwrap();
        fs::create_dir(d.join("sous")).unwrap();
        fs::write(d.join("sous").join("cache.pdf"), b"abc").unwrap();
        let later = u64::MAX / 2;
        let names = |list: Vec<Candidate>| -> Vec<String> {
            list.iter()
                .map(|c| c.path.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names(candidates_in(&d, later).unwrap()), vec!["fini.pdf"]);
        // Tout juste écrit : pas encore.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as u64;
        assert!(candidates_in(&d, now).unwrap().is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn copie_numerotee() {
        assert!(numbered_copy(Path::new("Rapport (2).pdf")));
        assert!(numbered_copy(Path::new("a (100)")));
        assert!(!numbered_copy(Path::new("Chapitre (2024).pdf")));
        assert!(!numbered_copy(Path::new("(2).pdf")));
        assert!(!numbered_copy(Path::new("Rapport.pdf")));
        assert!(!numbered_copy(Path::new("x (a).pdf")));
    }

    #[test]
    fn identiques_seulement_apres_comparaison_complete() {
        let d = dir("base");
        // Même taille, même début (64 Ko), différents à la fin : pas des doublons.
        let mut long = vec![7u8; 100_000];
        let a = put(&d, "a.bin", &long, 3);
        long[99_999] = 8;
        let b = put(&d, "b.bin", &long, 2);
        // Identiques : le nom d'origine est gardé, même arrivé après.
        let r = put(&d, "Rapport.pdf", b"%PDF-1.7 contenu", 9);
        let r1 = put(&d, "Rapport (1).pdf", b"%PDF-1.7 contenu", 1);
        let other = put(&d, "Autre.pdf", b"%PDF-1.7 contenu", 20);
        let empty1 = put(&d, "vide1", b"", 1);
        let empty2 = put(&d, "vide2", b"", 2);
        let found = Finder::new().find(
            &[a, b, r.clone(), r1.clone(), other.clone(), empty1, empty2],
            Limits::default(),
        );
        assert!(!found.partial);
        assert_eq!(found.groups.len(), 1, "{found:?}");
        let g = &found.groups[0];
        assert_eq!(g.keep, r.path, "le nom d'origine, pas la copie numérotée");
        // Puis le premier arrivé (Rapport, 9, avant Autre, 20) ; la copie
        // numérotée en dernier, même arrivée la première.
        assert_eq!(g.copies, vec![other.path.clone(), r1.path.clone()]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn plusieurs_classes_de_meme_taille() {
        let d = dir("classes");
        let x1 = put(&d, "x1", b"xxxx", 1);
        let y1 = put(&d, "y1", b"yyyy", 2);
        let x2 = put(&d, "x2", b"xxxx", 3);
        let y2 = put(&d, "y2", b"yyyy", 4);
        let z = put(&d, "z", b"zzzz", 5);
        let found = Finder::new().find(
            &[x1.clone(), y1.clone(), x2.clone(), y2.clone(), z],
            Limits::default(),
        );
        assert_eq!(found.groups.len(), 2);
        let keeps: Vec<_> = found.groups.iter().map(|g| g.keep.clone()).collect();
        assert!(keeps.contains(&x1.path) && keeps.contains(&y1.path));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn budget_partiel_puis_reprise_sans_relire() {
        let d = dir("budget");
        let files: Vec<Candidate> = (0..6)
            .map(|i| put(&d, &format!("f{i}"), &vec![(i / 2) as u8; 10_000], i))
            .collect();
        let mut finder = Finder::new();
        // De quoi lire quelques en-têtes et une comparaison à la fois.
        let small = Limits {
            budget: 45_000,
            max_file: 1 << 30,
        };
        let mut found = finder.find(&files, small);
        let mut rounds = 1;
        while found.partial {
            found = finder.find(&files, small);
            rounds += 1;
            assert!(rounds < 20, "la reprise doit avancer");
        }
        assert!(rounds > 1);
        assert_eq!(found.groups.len(), 3);
        assert_eq!(found, Finder::new().find(&files, Limits::default()));
        // Tout est en mémoire : un nouvel appel ne lit plus rien.
        let none = Limits {
            budget: 0,
            max_file: 1 << 30,
        };
        assert_eq!(finder.find(&files, none), found);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn trop_gros_jamais_lu_et_fichier_modifie_relu() {
        let d = dir("bornes");
        let a = put(&d, "a", &[1u8; 5000], 1);
        let b = put(&d, "b", &[1u8; 5000], 2);
        let tiny = Limits {
            budget: u64::MAX,
            max_file: 4000,
        };
        let mut finder = Finder::new();
        assert!(finder.find(&[a.clone(), b.clone()], tiny).groups.is_empty());
        assert_eq!(
            finder
                .find(&[a.clone(), b.clone()], Limits::default())
                .groups
                .len(),
            1
        );
        // `b` change (même taille) : sa nouvelle date le fait relire.
        fs::write(&b.path, [2u8; 5000]).unwrap();
        let b2 = Candidate { modified_ns: 2, ..b };
        assert!(finder.find(&[a, b2], Limits::default()).groups.is_empty());
        let _ = fs::remove_dir_all(&d);
    }
}
