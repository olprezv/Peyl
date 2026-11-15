# Jalon 17 : recherche par nom partout, Corbeille, (vitesse : en pause)

Demandé le 2026-11-14, dans cet ordre :

1. **corriger la recherche par nom** : chercher le nom d'un fichier ne le trouvait pas ;
2. **Corbeille, version simple** : pouvoir y accéder depuis IndexFiles ;
3. **ouverture d'un gros dossier plus fluide** (Téléchargements, vue en vignettes, sur
   le portable). **Mis en pause** : mesures commencées, rien de changé (section 4).

Le format de l'index sur disque ne change pas (`VERSION` inchangées).

## 1. Pourquoi un fichier ne se trouvait pas par son nom

Deux causes :

- **La fenêtre de recherche ne regardait jamais les noms.** Seul l'explorateur appelait
  `names::by_name` (jalon 10) ; la fenêtre de recherche ne montrait que les passages
  trouvés dans le contenu.
- **L'index ne contient que les fichiers dont il lit le texte.** `extract::file_kind`
  ne connaît que PDF, DOCX, PPTX, les textes et le code (et les images, avec l'OCR
  seulement) ; tout le reste est `Unsupported` et n'entre jamais dans l'index
  (`sync.rs`). Une photo sans OCR, un ZIP, un classeur Excel, une vidéo, un `.exe` ou
  un **dossier** étaient donc introuvables par leur nom, même dans l'explorateur.
  Et dans un dossier affiché **hors** du dossier indexé, la recherche par nom portait
  sur l'index, pas sur le dossier que l'on regardait.

## 2. Le catalogue des noms (`query::names::Catalog`)

Une liste **en mémoire** de tous les fichiers et dossiers sous le dossier indexé (les
exclusions mises à part : `node_modules`, `.git`…), avec leur taille et leur date.
Rien n'est écrit sur le disque.

| Champ | Rôle |
|---|---|
| `items: Vec<Item>` trié par chemin | ordre des composants : le contenu d'un dossier suit immédiatement le dossier, donc « ce dossier et ses sous-dossiers » est une **plage contiguë** (recherche dans un dossier et retrait d'un dossier par `partition_point`) |
| `Item.key: Box<str>` | le nom en minuscules sans accents, calculé une fois : une recherche ne fait que des `contains` |
| `Named { path, is_dir, stamp }` | ce qui est rendu ; `stamp` vient de la liste du dossier (sans relire chaque fichier), pour le filtre `modifié:` |
| `complete` | faux si un parcours borné s'est arrêté (`ScanLimits`) |

- **Construction** : `Catalog::scan`, un parcours `walkdir` (liens symboliques non
  suivis, dossiers illisibles sautés). Dans l'application, il est fait par le thread de
  surveillance **avant** la première passe d'indexation (priorité basse).
- **Mise à jour** : chaque `WatchEvent::Synced` porte les chemins changés (tous, y compris
  ceux que l'index ne lit pas). `Catalog::collect` les relit sur le disque **hors du
  verrou** (un dossier apparu est parcouru en entier, un chemin disparu sera retiré avec
  son contenu), puis `Catalog::apply` les applique sous le verrou d'écriture (retrait par
  plages, ajout, tri stable, doublons retirés en gardant la lecture la plus récente). Un
  `rescan` du watcher refait le catalogue entier.
- **Lecture seule** (un autre programme tient l'index) : un seul parcours, dans un thread
  à part ; pas de mise à jour (pas de watcher).
- **Ordre des résultats** : les noms qui commencent par le premier mot, puis les plus
  courts, puis **les dossiers avant les fichiers**, puis par chemin. `type:` écarte les
  dossiers ; un filtre mal écrit ne donne aucun nom (la recherche par contenu dit pourquoi).
- **Dossier affiché hors de l'index** (explorateur) : `Catalog::scan` borné à 100 000
  entrées et 1,5 s, gardé 30 s (`Engine::walked`) pour que chaque frappe ne relise pas le
  disque. `names_partial` le signale à l'interface.
- **Repli** : tant que le catalogue n'est pas prêt, l'ancienne recherche dans les chemins
  de l'index (`by_name`), marquée `names_partial`.

Mesures (`indexfiles-bench browse <dossier> --name <mots>`, qui mesure aussi le catalogue
depuis ce jalon) :

| Dossier | Entrées | Parcours | Mémoire | Recherche |
|---|---:|---:|---:|---:|
| `D:\Cours` (ton dossier indexé) | 129 | 9 ms | ≈ 0 | 4 µs |
| corpus synthétique du banc | 24 055 | 1,5 s à froid, 0,34 s ensuite | +6,2 Mo | 1,6 à 2,3 ms |
| un profil Windows entier | 306 534 | 25 s à froid | +117 Mo | 17 ms |

Limite : sur un dossier indexé démesuré (un profil entier), le catalogue coûte environ
400 octets par entrée et retarde la première passe du temps de son parcours. Pour des
dossiers de cours, c'est négligeable.

## 3. Ce qui change à l'écran

- **Fenêtre de recherche** : une section « Par le nom » (6 au plus) au-dessus de « Dans le
  contenu », un seul curseur pour les deux listes. Entrée sur un dossier l'ouvre dans
  l'explorateur ; Ctrl+Entrée le montre dans l'Explorateur de Windows. Le résumé compte
  les deux (« 3 par le nom, 23 dans le contenu… »). `open_file` accepte désormais un
  fichier du catalogue (`Engine::is_known`), toujours rien hors du dossier indexé.
- **Correction du clavier** (trouvée par une autre session, refaite ici) : les touches ne
  sont écoutées que sur la barre de recherche ; après un clic sur un résultat, flèches et
  Entrée ne faisaient plus rien. Un clic sur un résultat, ou dans une zone vide de la
  liste, rend maintenant le clavier à la barre (sauf si du texte vient d'être sélectionné
  dans un extrait).
- **Explorateur** : les noms viennent du catalogue (fichiers non indexés et dossiers
  compris) ; un dossier trouvé s'ouvre sur place ; hors de l'index, les noms du dossier
  affiché (« 4 par le nom dans ce dossier (hors de l'index : pas de recherche dans le
  contenu) »).
- **Corbeille** : un bouton « Corbeille · s'ouvre dans Windows » à côté des lecteurs, sur
  l'accueil. Il lance `explorer.exe shell:RecycleBinFolder` (commande
  `explorer_recycle_bin`, `shell::recycle_bin`). La confirmation de suppression dit où la
  trouver. IndexFiles ne montre pas lui-même le contenu de la Corbeille (version complète,
  avec « Restaurer » : non faite, au choix de l'auteur).

Rendus hors écran vérifiés (`tools/apercu-ui/rendre.sh`) : fenêtre de recherche (clair,
sombre), résultats de l'explorateur, accueil (large et étroit). Le bouton Corbeille n'a
pas été cliqué pour de vrai (il ouvrirait une fenêtre sur l'écran de l'auteur).

## 4. Vitesse à l'ouverture d'un gros dossier : en pause

Ce qui a été fait :

- `tools/mesure-explorateur.ps1` compte maintenant le **CPU et la mémoire des processus
  WebView2** de l'application (descendants de son processus), qui décodent les images et
  dessinent la page. Ils n'étaient pas comptés au jalon 16.
- Dossier d'essai de 3 030 fichiers : `target\bench\gros` (Téléchargements six fois, en
  liens physiques, sans place prise).
- **Une seule mesure valable** (`D:\Basics`, 517 entrées, cache vide, 20 s, sans défiler) :
  CPU application 0,6 s, **CPU WebView2 4,9 s**, mémoire WebView2 privée 205 Mo ;
  affichage du dossier 90 ms, mais **deux tâches longues** de l'interface (136 ms et
  83 ms) à l'ouverture ; **0 vignette** produite (au jalon 16 : 25 en 0,6 s) : à
  comprendre avant toute conclusion (fenêtre cachée ? régression ?).

**Piste principale** : le coût est côté WebView2 (rendu de la page, décodage des images),
pas dans le Rust ; les deux tâches longues sont des à-coups visibles à l'ouverture.

À faire à la reprise :

1. Comprendre les 0 vignettes de la mesure (refaire avec `-Defile`, comparer au jalon 16).
2. Profiler les deux tâches longues (création de ~500 tuiles réactives ? aperçu du premier
   fichier sélectionné ? icônes ?).
3. Mesurer `target\bench\gros` (3 030 fichiers).
4. Pistes : demander d'abord à Windows les vignettes qu'il a **déjà en cache**
   (`SIIGBF_INCACHEONLY`) ; listes non réactives en profondeur (`shallowRef`/`markRaw`) ;
   aperçu du premier fichier après l'affichage.

**Précaution** : l'application installée ne doit pas tourner pendant les mesures. Sinon
l'instance unique reçoit les arguments de l'essai (`--hidden --explorer <dossier>`) :
c'est arrivé une fois pendant ce jalon (l'explorateur installé a pu aller, caché, sur
`target\bench\gros` ; rien n'a été modifié).

## 5. Tests

- `core` : `names` (catalogue de tous les fichiers et dossiers, exclusions, filtres,
  dossier en portée ; mise à jour par chemins : dossier supprimé avec son contenu sans
  emporter `Cours2`, dossier apparu, fichier modifié gardé une fois ; parcours borné).
- `app` : `lister_chercher_dans_le_dossier` : un PNG non indexé et un dossier trouvés par
  leur nom, `is_known` contre `is_indexed`, exclusions, noms dans la fenêtre de recherche,
  dossier hors de l'index parcouru, **classeur ajouté puis supprimé suivi par le watcher**.
- `cargo fmt`, `cargo clippy --workspace --all-targets` sans avertissement,
  `cargo test --workspace` vert, `npm run build` (vue-tsc) vert.

## 6. Comment tester

1. Installer avec `target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe` (dans le
   même dossier que l'actuel, `D:\App\IndexFiles`).
2. Fenêtre de recherche (raccourci) : taper le nom d'un fichier que l'index ne lit pas
   (une photo, un `.xlsx`, un `.zip`) ou d'un dossier : il apparaît sous « Par le nom ».
   Entrée l'ouvre ; sur un dossier, l'explorateur s'ouvre dessus.
3. Cliquer sur un résultat, puis utiliser les flèches et Entrée : elles doivent marcher.
   Pareil après un clic dans une zone vide de la liste.
4. Explorateur : chercher un nom dans un dossier hors du dossier indexé (Téléchargements
   s'il n'est pas indexé) : les noms de ce dossier apparaissent.
5. Créer un fichier dans le dossier indexé, attendre une seconde, le chercher par son nom.
6. Accueil : « Corbeille » ouvre la Corbeille de Windows.
