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
- **Interface** (jalon 6) : Tauri 2 et Vue 3. Fenêtre principale : l'explorateur (jalons
  10 à 12) ; fenêtre de recherche type Spotlight au raccourci global. Crate
  `indexfiles-app` (`crates/app`) ; sa logique vit dans `engine.rs` et `explorer.rs`, sans
  Tauri, et réutilise `indexfiles-core` directement. Installeur NSIS par utilisateur
  (`npm run bundle`, crochet de désinstallation `crates/app/installer-hooks.nsh`). Interface dans `ui/` (Vite, sans
  serveur : pas de `devUrl`, `ui/dist` embarqué).
- **OCR** (jalon 4) : Tesseract en local, pour les images et les PDF scannés, lancé en
  sous-processus (`tesseract.exe`). Installé dans `D:\Programs\Tesseract-OCR` (modèles
  `eng`, `fra`, `osd`). OCR désactivé par défaut, activé par `index --ocr` ou dans les réglages de l'application.
  Tesseract n'est pas embarqué dans l'application (décision du jalon 6).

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
6. Interface Tauri type Spotlight. **✔ terminé** (explication : `docs/jalon6.md`)
   - WebView2 contacte Microsoft (voir `docs/jalon6.md`, section 9.3) : **décidé le 2026-12-09**,
     accepté et signalé dans le README (question « Rien ne part vraiment sur Internet ? », avec
     le blocage par le pare-feu en option). Ne plus écrire « sans réseau » sans cette réserve.
7. Performance : benchmark sur plus de 20 000 fichiers, profilage, optimisations.
   **✔ terminé** (explication et mesures : `docs/jalon7.md`)
8. Performance, suite : analyse en parallèle, rang des chemins, CRC rapide, fusion au
   fil de l'eau. **✔ terminé** (explication et mesures : `docs/jalon8.md`)
9. Performance, troisième passe : profil de l'analyse, détection de langue, découpage
   ASCII, cache de mots compact, file plus longue, positions sautées sans décodage.
   **✔ terminé** (explication et mesures : `docs/jalon9.md`)
10. Explorateur de fichiers : deuxième fenêtre, tous les lecteurs, état d'index de chaque
    fichier, recherche dans le dossier affiché (nom et contenu), opérations sûres
    (renommer sans écraser, nouveau dossier, Corbeille, jamais de suppression définitive).
    **✔ terminé** (explication et mesures : `docs/jalon10.md`)
11. Explorateur, deuxième passe : copier/couper/coller et glisser-déposer (jamais
    d'écrasement, déplacement entre volumes sans perte), onglets, arbre, icônes de
    Windows, filtres `type:` et `modifié:`, ouverture à la bonne page ou ligne.
    **✔ terminé** (explication : `docs/jalon11.md`)
12. Vraie application : l'explorateur devient la fenêtre principale (double-clic, menu
    Démarrer, zone de notification), installeur NSIS par utilisateur, en français.
    **✔ terminé** (explication : `docs/jalon12.md`)
13. Refonte de l'interface, l'explorateur d'abord : jetons de couleur clair/sombre
    (cahier, ardoise), Bahnschrift et Sitka, aperçu en cartouche, colonnes en requêtes de
    conteneur, index rétrogradé au second plan. Interface seulement (`ui/src`).
    **✔ terminé** (explication : `docs/jalon13.md`)
   - Priorité de l'auteur depuis le jalon 13 : l'explorateur avant l'indexeur.
14. Deuxième refonte, choisie sur maquettes : escalier d'intercalaires (le chemin une fois,
    à gauche), grille de vignettes (Windows pour tout, PDF par `Windows.Data.Pdf`), aperçu
    en grand (Espace), accueil éditable (`home.json`), ambiance « atelier ». Arbre et volet
    d'aperçu retirés. **✔ terminé** (explication : `docs/jalon14.md`)
   - Accueil en cartes, ambiance « atelier » et apparence générale : validés par l'auteur
     le 2026-11-14 (« en soi ça me va »).
15. Vignettes : deux threads (file à deux étages, pages d'abord), cache sur le disque
    (`<données>/vignettes`, 256 Mo). Aperçu Office (`IPreviewHandler`) essayé par une
    sonde puis écarté : il lance Word/PowerPoint invisibles, et Word ne se referme pas.
    **✔ terminé** (explication et mesures : `docs/jalon15.md`)
16. Performance de l'explorateur (vignettes seulement quand le défilement se calme, un PDF
    à la fois, protocoles `ifimg`/`ifmedia` au lieu de base64), vue compacte sans aperçu,
    aperçu Office maison (`extract/document.rs`), vidéos et sons, lien avec Norl (`web.rs` ;
    côté Norl : branche locale `indexfiles` de `D:\Code\Norl`, ni poussée ni fusionnée).
    **✔ terminé** (explication et mesures : `docs/jalon16.md`)
17. Recherche par nom partout (catalogue en mémoire de tous les fichiers et dossiers,
    tenu à jour par le watcher ; fenêtre de recherche comprise), Corbeille de Windows
    depuis l'accueil, vitesse d'ouverture d'un gros dossier (une image pour tous les
    dossiers ordinaires, icônes gardées sur le disque ; mesures qui imposent la vue).
    **✔ terminé** (explication et mesures : `docs/jalon17.md`)
   - Mesures : fermer d'abord l'application installée (`D:\App\IndexFiles`), sinon son
     instance unique reçoit les arguments de l'essai.
   - La suite (pistes de `docs/jalon16.md` section 9, `docs/jalon11.md` section 11 et
     `docs/jalon12.md`) ne démarre que sur demande explicite.
   - Norl (`D:\Code\Norl`) est le **navigateur** de l'auteur, un autre dépôt avec ses
     propres règles (son README) : fusionner une PR y publie une version chez ses amis. Ne
     jamais pousser ni fusionner sans demande explicite.
18. Plusieurs dossiers indexés dans un même index (`MANIFEST` v3), emplacement de l'index
    réglable (`emplacement-index.txt`), Corbeille dans l'explorateur (lister, restaurer),
    presse-papiers de Windows (`CF_HDROP`), filtres `taille:` et `dans:`, fenêtre de
    l'explorateur retenue (`<données>\fenetre.json`). **✔ terminé** (explication :
    `docs/jalon18.md`)
   - Un index v3 n'est pas lisible par l'application du jalon 17 : réinstaller avant de
     lancer le nouveau CLI sur l'index réel.
19. Extraction plus complète (en-têtes DOCX, texte des images DOCX/PPTX par l'OCR, pages
    à l'envers, images PDF `ICCBased`), `MANIFEST` v4 (version de l'extraction : index
    reconstruit quand elle change), fautes dans le suffixe, WAND mesuré et écarté, formats
    d'Excel et diapositives à leur place dans l'aperçu. **✔ terminé** (explication :
    `docs/jalon19.md`)
   - Un index v4 n'est pas lisible par l'application du jalon 18 : réinstaller avant.
20. Pages scannées non décodables (CCITT, JBIG2…) rendues par Windows pour l'OCR
    (`extract::VERSION` 2), diapositives en couleurs (thème, fonds, formes simples,
    garde-fou de contraste ; `extract/color.rs`), graphiques d'Office dans l'aperçu
    (`extract/chart.rs`, `ChartView.vue`). **✔ terminé** (explication : `docs/jalon20.md`)
21. Catalogue des noms écrit sur le disque pour Norl-Launc (`noms.ixn` dans le dossier
    d'index, `store/catalog.rs` : forme compacte, lecteur `CatalogFile` aux mêmes
    résultats que `Catalog::search`, écriture regroupée par l'application).
    **✔ terminé** (explication et mesures : `docs/jalon21.md`)
   - Le reste du jalon 21 « recherche » (noms sur tous les lecteurs, OCR proposé, classement)
     attend toujours l'auteur (`docs/A_FAIRE.md`).
22. Téléchargements rangés par date d'arrivée (création sur le disque) : vues « Par date »
    (groupes repliables) et « Journal » (frise), retenues par dossier, copies « (n) »
    repliées, trait « dernière visite » ; carte Téléchargements sur l'accueil (en cours,
    nouveaux, nettoyage, doublons) ; `--explorer --home`. Choisi sur maquettes
    (« Ranger dans… » écarté). **✔ terminé** (explication : `docs/jalon22.md`)
   - Tests de l'interface : `npm test` dans `ui/` (`node --test`, sans dépendance).
   - Téléchargements de Norl en cours : `downloads-progress.json` (contrat :
     `D:\Code\Norl\docs\downloads-progress.md`), lu par `crates/app/src/norl_progress.rs`.
23. Qualité et suites : CI GitHub (`.github/workflows/ci.yml` : Linux et interface à
    chaque envoi, Windows à la main ou le lundi), allers-retours tirés au hasard
    (`store/roundtrip.rs`, splitmix64, `INDEXFILES_GRAINE`), documents abîmés
    (`tests/corrupt_files.rs`), catalogue des noms compact en mémoire (base `Compact` +
    superposition, rebasage après l'écriture de `noms.ixn`), « Par date » en vignettes et
    selon la modification, doublons au contenu identique (`duplicates.rs`) sur la carte
    Téléchargements. **✔ terminé** (explication et mesures : `docs/jalon23.md`)
   - Tests réservés à Windows : `#[cfg(windows)]` avec la raison en commentaire.
24. L'application s'appelle **Peyl** (choisi sur planches) ; logo « Feuillets, Nuit »
    (`crates/app/icons/source.svg` et `source-petit.svg`, `tools/icones`). Seul le nom
    affiché change (`productName`) : l'identifiant `fr.indexfiles`,
    `%LOCALAPPDATA%\IndexFiles`, `indexfiles-app.exe` et le CLI `indexfiles` gardent
    le leur. L'installeur désinstalle l'ancien IndexFiles en silence (données
    gardées). Norl cherche `Uninstall\Peyl` puis `Uninstall\IndexFiles` (PR #116).
    **✔ terminé** (explication : `docs/jalon24.md`)
25. L'explorateur s'ouvre sur l'accueil seul (réglage `restoreTabs` pour retrouver les
    onglets) ; favoris en tête de la colonne de gauche (maquette A choisie sur quatre),
    étoile du titre, Ctrl+1 à 9, rangés par glisser, dans `<données>\favoris.json`
    (`crates/app/src/favorites.rs`, `ui/src/explorer/favorites.ts`).
    **✔ terminé** (explication : `docs/jalon25.md`)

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
  illisible est noté puis ignoré. Les chemins de plus de 260 caractères sont testés
  depuis le jalon 7 (`core/tests/long_paths.rs`).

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
cargo run -q -p indexfiles-cli -- index <dossier>... [--full] [--ocr [--tesseract EXE]] [--threads N] [-v] [--index-dir D]
cargo run -q -p indexfiles-cli -- watch <dossier>... [--ocr [--tesseract EXE]] [-v] [--index-dir D]
cargo run -q -p indexfiles-cli -- search "<requête>" [--scores] [--limit N] [--index-dir D]
# requête : mots, "phrase", -exclu, OR, mot~, type:pdf, -type:md, modifié:2025-09, modifié:7j,
#           taille:>10mo, taille:2mo..20mo, dans:Maths, dans:"Web Prog", -dans:Archives
cargo run -q -p indexfiles-cli -- stats [--index-dir D]
```

Banc d'essai (jalon 7, voir `docs/jalon7.md` section 14) : corpus et index de mesure
dans `target/bench/` (ignoré par git). Les mesures de temps se font sur un binaire déjà
lancé une fois : la première lecture d'un fichier, et souvent le premier lancement d'un
binaire fraîchement compilé, sont freinés par l'antivirus.

```
cargo build --release -p indexfiles-bench
target\release\indexfiles-bench corpus target\bench\synth --files 20000
target\release\indexfiles-bench index target\bench\synth --index-dir target\bench\idx-synth [--threads N]
target\release\indexfiles-bench extract target\bench\synth [--every N]
target\release\indexfiles-bench search --index-dir target\bench\idx-synth --suite synth|rust
target\release\indexfiles-bench compact --index-dir target\bench\idx-synth   # un seul segment (jalon 8)
target\release\indexfiles-bench analyze target\bench\synth [--every 8]   # profil de l'analyse (jalon 9)
target\release\indexfiles-bench browse C:\Windows\WinSxS [--index-dir D --name mots]   # listing, tri, recherche par nom (jalon 10)
target\release\indexfiles-bench names D:\ --index-dir D [--scope D:\Cours]   # catalogue des noms, mémoire (jalons 21, 23)
target\release\indexfiles-bench duplicates <dossier>   # fichiers au contenu identique (jalon 23, lecture seule)
```

Application (depuis `ui/`, après `npm install`) :

```
npm run build                        # vue-tsc + vite build → ui/dist
npm run app                          # build puis `tauri dev` (aucun serveur local)
npm run tauri -- build --no-bundle   # target/release/indexfiles-app.exe (ne refait pas ui/dist : npm run build avant)
npm run bundle                       # installeur NSIS → target/release/bundle/nsis/ (jalon 12)
```

L'index est enregistré par défaut dans `%LOCALAPPDATA%\IndexFiles\index`. Pour les
essais, toujours passer `--index-dir` vers un dossier temporaire, afin de ne pas
écraser l'index réel de l'utilisateur. Pour l'application, définir
`INDEXFILES_DATA_DIR` (réglages et index) vers un dossier temporaire avant de la lancer
(il n'isole **pas** le profil WebView2 : `localStorage`, donc la vue et les onglets de
l'explorateur, restent ceux de l'application installée, dans `%LOCALAPPDATA%\fr.indexfiles` ;
`INDEXFILES_PERF=vue=large` impose la vue sans rien enregistrer, jalon 17) ;
`INDEXFILES_TRACE=1` journalise les commandes sur stderr (jalon 16 : avec aussi les
tâches longues et temps d'affichage de l'interface ; `INDEXFILES_PERF=defile` ajoute un
défilement automatique ; `tools/mesure-explorateur.ps1` mesure CPU, mémoire et vignettes
sur un dossier, application cachée, voir `docs/jalon16.md`). Ne pas faire de captures
d'écran ni simuler de frappes : l'écran est celui de l'auteur, souvent en cours
d'utilisation. Pour voir l'interface, la rendre hors écran avec
`tools/apercu-ui/rendre.sh` (Chrome headless, faux pont Tauri, données inventées ; voir
`docs/jalon13.md`, section 6). Lancer l'application avec `--hidden` pour les essais sans fenêtre ;
`--hidden --explorer <dossier>` crée l'explorateur (jalon 10) sans le montrer. Après un
lancement arrêté de force, attendre que son processus WebView2 orphelin se termine (une
minute environ) : sinon le suivant échoue (`0x800700AA`, ressource en cours d'utilisation).
Ne jamais créer de fenêtre avec d'autres `additionalBrowserArgs` que ceux de `main`.

`index` est incrémental (seuls les fichiers changés sont relus) ; `watch` tient l'index à
jour au fil de l'eau. Un seul écrivain par dossier d'index (fichier `LOCK`) : un `index`
lancé pendant un `watch` sur le même `--index-dir` est refusé.

Format sur disque : ne jamais le modifier sans changer `VERSION` dans
`store/segment.rs` (format des segments) ou dans `store/manifest.rs` (format du
`MANIFEST`), et mettre à jour `docs/jalon2.md` et `docs/jalon5.md`.
Le catalogue des noms (`noms.ixn`, jalon 21) a sa propre `VERSION` dans `store/catalog.rs`
(mettre à jour `docs/jalon21.md`) ; Norl-Launc le lit, ne pas le changer sans le prévenir.

Code `unsafe` : interdit dans `indexfiles-core` et `indexfiles-app`
(`#![deny(unsafe_code)]`), sauf dans `core/src/watch/win32.rs` (FFI vers kernel32, shell32, ole32, user32, gdi32,
shlwapi, runtimeobject, shcore, advapi32 et gdiplus : watcher, priorités, mémoire ; lecteurs,
dossiers connus, Corbeille au jalon 10 ; copie, déplacement, dates locales, icônes,
programme associé au jalon 11 ; vignettes et pages de PDF (WinRT `Windows.Data.Pdf`) au
jalon 14 ; programmes installés, registre en lecture seule, au jalon 16 ; image retournée avant l'OCR (GDI+) au jalon 19 ; page de PDF rendue pour l'OCR au jalon 20),
où chaque bloc porte un commentaire `SAFETY`.

Réseau : l'interface n'a ni `devUrl`, ni plugin `http`/`updater`, ni police web ; la CSP de
`crates/app/tauri.conf.json` reste stricte. Depuis le jalon 16, elle ne s'ouvre qu'aux
protocoles de l'application `http://ifimg.localhost` (vignettes) et
`http://ifmedia.localhost` (fichiers montrés par l'aperçu), interceptés par WebView2 dans le
processus, sans réseau. Les arguments `additionalBrowserArgs` coupent
le réseau de WebView2 : les garder si on les modifie (ils remplacent ceux de Tauri).

Les binaires compilés s'appellent `indexfiles` (CLI, `target/debug/indexfiles.exe`) et
`indexfiles-app` (application).

## Pistes notées le 2026-11-20
Avant le prochain jalon, lire `PISTES.md` (pistes propres à ce projet) et
`PISTES-ECOSYSTEME.md` (décisions communes à l'écosystème, sources et licences), tous deux à
la racine. Ce sont des propositions : rien n'est engagé sans l'accord de l'utilisateur.
