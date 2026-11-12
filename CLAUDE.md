# IndexFiles : moteur de recherche personnel local

Moteur de recherche plein texte pour les fichiers personnels d'un étudiant ingénieur
(cours, slides, notes, code, scans). Le but est de retrouver n'importe quel passage en
quelques millisecondes. Le projet est aussi une **vitrine technique** : le cœur du moteur
est écrit de zéro.

## Contraintes non négociables

- **100 % local** : aucun appel réseau, aucune télémétrie, aucun compte, aucune API IA.
  Aucune dépendance ne doit ouvrir de socket à l'exécution.
- **Windows 11 en priorité** (laptop modeste, puis PC fixe). L'outil reste léger en RAM
  et en CPU pendant l'indexation : threads limités, priorité basse, budget mémoire borné.
- **Écrits de zéro dans ce dépôt** : l'index inversé, la tokenisation et le classement.
  - Interdit : Tantivy, Lucene, Meilisearch, SQLite FTS, ou tout autre moteur de recherche
    ou bibliothèque d'indexation existant.
  - Autorisé : les bibliothèques qui **lisent des formats de fichiers** (PDF, DOCX, PPTX…)
    et l'OCR.
  - En cas de doute sur une dépendance, demander avant de l'ajouter.

## Stack

- **Cœur** : Rust, en workspace Cargo. La crate `indexfiles-core` est une bibliothèque
  (extraction, analyse, index, requêtes). La crate `indexfiles-cli` est un binaire mince.
- **Interface** (jalon 6) : Tauri 2 et Vue 3, fenêtre type Spotlight ouverte par raccourci
  global. Elle réutilise `indexfiles-core` directement.
- **OCR** (jalon 4) : Tesseract en local, pour les images et les PDF scannés, lancé en
  sous-processus (`tesseract.exe`). Installé dans `D:\Programs\Tesseract-OCR` (modèles
  `eng`, `fra`, `osd`). OCR désactivé par défaut, activé par `index --ocr`. Le packaging
  avec l'application se décidera au jalon 6.

## Jalons

1. Squelette Rust, extraction TXT/Markdown/PDF, index inversé en mémoire, recherche
   booléenne en CLI. **✔ terminé**
2. Index persistant sur disque, compressé (delta + varint), rechargeable au démarrage.
   **✔ terminé** (explication : `docs/jalon2.md`)
3. BM25, phrase exacte (via les positions), tolérance aux fautes (Levenshtein ou automate).
   **✔ terminé** (explication : `docs/jalon3.md`)
4. DOCX, PPTX, OCR. **✔ terminé** (explication : `docs/jalon4.md`)
5. Watcher incrémental, résistance aux crashs, recherche concurrente pendant l'indexation.
   **✔ terminé** (explication : `docs/jalon5.md`)
   - Prochain : jalon 6, à démarrer seulement sur demande explicite.
6. Interface Tauri type Spotlight.
7. Performance : benchmark sur plus de 20 000 fichiers, profilage, optimisations.

**Règle de travail : ne faire que le jalon en cours, puis s'arrêter, résumer ce qui a été
fait, expliquer comment le tester et annoncer le plan du jalon suivant.**

## Façon de travailler

- Faire le jalon **d'un seul tenant**, sans proposer les choix un par un (ne demander que
  ce qui bloque vraiment), puis écrire `docs/jalonN.md`, qui explique chaque structure de
  données et chaque choix. Référence : `docs/architecture.md`.
- Objectif à long terme de l'auteur : faire de l'outil un **explorateur de fichiers**,
  pas seulement un moteur de recherche. Garder les API de `indexfiles-core`
  indépendantes de l'interface.
- Tests unitaires dès le jalon 1 (tokenisation, index, recherche), plus des tests
  d'intégration sur le jeu de fichiers `tests/fixtures/`, qui est versionné.
- Un commit Git par étape cohérente, avec un message clair.
- Les fixtures sont marquées `-text` dans `.gitattributes` : ne pas les normaliser
  (CRLF, BOM et encodages non UTF-8 y sont testés volontairement).
- Robustesse Windows : gérer le BOM UTF-8, les fins de ligne CRLF, les fichiers non UTF-8
  (repli en Windows-1252), sans jamais paniquer sur un fichier invalide. Un fichier
  illisible est noté puis ignoré. Les chemins de plus de 260 caractères ne sont pas
  encore testés (à vérifier au jalon 7).

- Avant chaque commit : `cargo fmt --all`, `cargo clippy --workspace --all-targets` sans
  avertissement, `cargo test --workspace` vert.
- Rust est installé sur D: (`D:\Rust\cargo\bin`). Si `cargo` est introuvable dans une
  session ouverte avant l'installation, préfixer les commandes :
  `$env:PATH = "D:\Rust\cargo\bin;$env:PATH"` (PowerShell).

## Commandes

```
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets
cargo run -q -p indexfiles-cli -- index <dossier> [--full] [--ocr [--tesseract EXE]] [-v] [--index-dir D]
cargo run -q -p indexfiles-cli -- watch <dossier> [--ocr [--tesseract EXE]] [-v] [--index-dir D]
cargo run -q -p indexfiles-cli -- search "<requête>" [--scores] [--limit N] [--index-dir D]
cargo run -q -p indexfiles-cli -- stats [--index-dir D]
```

L'index est enregistré par défaut dans `%LOCALAPPDATA%\IndexFiles\index`. Pour les
essais, toujours passer `--index-dir` vers un dossier temporaire, afin de ne pas
écraser l'index réel de l'utilisateur.

`index` est incrémental (seuls les fichiers changés sont relus) ; `watch` tient l'index à
jour au fil de l'eau. Un seul écrivain par dossier d'index (fichier `LOCK`) : un `index`
lancé pendant un `watch` sur le même `--index-dir` est refusé.

Format sur disque : ne jamais le modifier sans changer `VERSION` dans
`store/segment.rs` (format des segments) ou dans `store/manifest.rs` (format du
`MANIFEST`), et mettre à jour `docs/jalon2.md` et `docs/jalon5.md`.

Code `unsafe` : interdit dans toute la crate (`#![deny(unsafe_code)]`), sauf dans
`watch/win32.rs` (FFI du watcher), où chaque bloc porte un commentaire `SAFETY`.

Le binaire compilé s'appelle `indexfiles` (`target/debug/indexfiles.exe`).
