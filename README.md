# IndexFiles

Un moteur de recherche plein texte et un explorateur de fichiers pour Windows, **100 % local**.
Il retrouve en quelques millisecondes n'importe quel passage dans ses fichiers : cours, slides,
notes, code, scans.

Le cœur du moteur est **écrit de zéro** en Rust : index inversé, tokenisation, racinisation,
classement, format sur disque, tolérance aux fautes. Aucun moteur existant n'est utilisé
(pas de Tantivy, Lucene, Meilisearch ni SQLite FTS). Les seules bibliothèques servent à lire
des formats de fichiers.

- **Aucun réseau** : ni télémétrie, ni compte, ni API d'IA. Aucune dépendance n'ouvre de socket.
- **Léger** : prévu pour un portable modeste. L'indexation tourne en priorité basse, avec peu
  de threads et une mémoire bornée.

## Ce qu'il sait faire

**Recherche**
- Classement **BM25**, phrases exactes (`"série de Fourier"`), exclusions (`-brouillon`), `OR`.
- **Tolérance aux fautes** grâce à un automate de Levenshtein sur le vocabulaire (`fourrier~`).
- Français et anglais : minuscules, accents retirés, mots vides, racinisation Snowball
  traduite à la main, détection de la langue.
- Filtres : `type:pdf`, `modifié:2025-09`, `modifié:7j`, `taille:>10mo`, `dans:Maths`,
  `-dans:Archives`.
- Recherche par **nom** dans tous les fichiers et dossiers indexés (catalogue en mémoire).
- Ouverture d'un résultat à la bonne **page** (PDF) ou à la bonne **ligne** (code, Markdown).

**Formats**
- Texte, Markdown, code (BOM, CRLF, UTF-16 et Windows-1252 gérés).
- PDF page par page, DOCX (en-têtes compris), PPTX, XLSX.
- **OCR** avec Tesseract (désactivé par défaut) : images, PDF scannés, images intégrées aux
  DOCX et PPTX, pages à l'envers.

**Index**
- Persistant et compressé (delta + varint, CRC32), découpé en segments fusionnés par niveaux.
- **Incrémental** : seuls les fichiers modifiés sont relus. Un watcher tient l'index à jour
  au fil de l'eau.
- Résiste aux crashs (manifeste écrit de façon atomique) et accepte les recherches pendant
  l'indexation.
- Plusieurs dossiers dans un même index, dont l'emplacement est réglable.

**Application** (Tauri 2 + Vue 3)
- **Explorateur de fichiers** en fenêtre principale :
  - intercalaires en escalier pour le chemin ;
  - grille de vignettes ;
  - aperçu en grand avec Espace : PDF, images, vidéos, sons, et DOCX/PPTX/XLSX affichés sans
    Office, diapositives en couleurs et graphiques compris ;
  - onglets, copier/couper/coller et glisser-déposer sans jamais écraser un fichier ;
  - Corbeille de Windows (jamais de suppression définitive) ;
  - presse-papiers de Windows ;
  - recherche dans le dossier affiché.
- Fenêtre de recherche de type Spotlight, ouverte par un raccourci global.
- Installeur NSIS par utilisateur, en français, sans droits administrateur.

## Quelques mesures

Mesuré sur un portable (i5-12450H) avec un corpus synthétique de 20 003 fichiers : notes,
code, PDF, DOCX/PPTX, journaux. Le détail est dans `docs/jalon7.md` à `docs/jalon9.md`.

| mesure | résultat |
|---|---|
| première indexation, 20 003 fichiers, 3 threads | 18 à 22 s |
| passe sans changement, 20 003 fichiers | 0,5 s |
| pic de mémoire pendant l'indexation | ~250 Mo |
| mémoire après ouverture de l'index | 30 Mo |
| mot très fréquent (9 833 résultats) | 0,47 ms |
| `iterator` dans la doc de Rust (65 910 fichiers) | 0,7 ms |
| recherche approchée sur 198 000 termes | 4 à 5 ms |

## Organisation

```
crates/
  core/    indexfiles-core : la bibliothèque (extraction, analyse, index, requêtes, explorateur)
  cli/     indexfiles      : binaire en ligne de commande
  app/     indexfiles-app  : application Tauri (engine.rs et explorer.rs sans Tauri)
  bench/   indexfiles-bench: corpus synthétique et mesures
ui/        interface Vue 3 (Vite), embarquée dans l'application
docs/      architecture.md et une explication par jalon (jalon2.md … jalon20.md)
tests/fixtures/   jeu de fichiers des tests d'intégration
```

Le code `unsafe` est interdit dans `core` et `app`. Seule exception : `core/src/watch/win32.rs`,
qui contient la FFI Windows écrite à la main (watcher, Corbeille, vignettes, `Windows.Data.Pdf`,
etc.). Chaque bloc y porte un commentaire `SAFETY`.

## Compiler et utiliser

Prérequis : Rust (stable, MSVC) et Node.js pour l'interface. Tesseract est facultatif (OCR).

```
cargo build
cargo test --workspace

# Ligne de commande
cargo run -q -p indexfiles-cli -- index <dossier>... [--ocr] [--index-dir D]
cargo run -q -p indexfiles-cli -- watch <dossier>...
cargo run -q -p indexfiles-cli -- search "fourier -brouillon type:pdf" [--scores]
cargo run -q -p indexfiles-cli -- stats

# Application (depuis ui/)
npm install
npm run app       # compile l'interface et lance l'application
npm run bundle    # installeur → target/release/bundle/nsis/
```

L'index est enregistré par défaut dans `%LOCALAPPDATA%\IndexFiles\index`. Pour des essais,
passez `--index-dir` (CLI) ou définissez `INDEXFILES_DATA_DIR` (application) vers un dossier
temporaire.

## Documentation

- `docs/architecture.md` : vue d'ensemble des modules.
- `docs/jalon2.md` et `docs/jalon5.md` : format sur disque octet par octet, manifeste,
  écriture incrémentale.
- `docs/jalonN.md` : chaque structure de données et chaque choix, jalon par jalon.

## Limites connues

- Windows uniquement (la FFI du watcher, des vignettes et de la Corbeille est propre à Windows).
- Le runtime WebView2 de Microsoft ouvre lui-même une connexion que les arguments de Chromium
  ne coupent pas. L'application et ses pages n'en font aucune (voir `docs/jalon6.md`, section 9.3).
