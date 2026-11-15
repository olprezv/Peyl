# Jalon 17 : recherche par nom partout, Corbeille, vitesse d'ouverture

Demandé le 2026-11-14, dans cet ordre :

1. **corriger la recherche par nom** : chercher le nom d'un fichier ne le trouvait pas ;
2. **Corbeille, version simple** : pouvoir y accéder depuis IndexFiles ;
3. **ouverture d'un gros dossier plus fluide** (Téléchargements, vue en vignettes, sur
   le portable). Mis en pause, puis repris le même jour (section 4).

Le format de l'index sur disque ne change pas (`VERSION` inchangées). Le cache des
vignettes sur le disque garde son format (`IFV1`) ; il reçoit seulement des icônes en
plus (section 4.4).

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

## 4. Vitesse à l'ouverture d'un gros dossier

### 4.1 Pourquoi la première mesure donnait 0 vignette

Ni une fenêtre cachée ni une régression : **les essais n'étaient pas en vue vignettes.**
`INDEXFILES_DATA_DIR` sépare les réglages, l'index et le cache des vignettes, mais **pas
le profil WebView2** (`%LOCALAPPDATA%\fr.indexfiles\EBWebView`), où vit le
`localStorage`. Or la vue choisie (grandes vignettes, petites, compacte, liste) et les
onglets de l'explorateur sont rangés dans ce `localStorage`. Un essai reprenait donc la
dernière vue de l'application installée : la liste, sans aucune vignette.

Deux conséquences, et leurs corrections :

- **Mesures faussées.** `INDEXFILES_PERF` devient une liste séparée par des virgules :
  `defile` (jalon 16) et maintenant `vue=large|small|compact|list`, qui **impose la vue**
  (`perf_mode`, `parse_perf` dans `main.rs` ; `perf.ts` ; `ExplorerApp.vue`). Pendant un
  tel essai, ni la vue ni les onglets ne sont lus ou enregistrés, et un seul onglet
  s'ouvre, celui de `--explorer`. `tools/mesure-explorateur.ps1` prend `-Vue`
  (`large` par défaut). La trace d'ouverture d'un dossier donne la vue.
- **Tes onglets touchés.** Les essais du jalon 17, avant cette correction, ont ajouté
  deux onglets à ceux que l'application installée rouvre : `D:\Basics` et
  `D:\Code\IndexFiles\target\bench\gros`. Je n'ai pas modifié ce stockage : ferme ces
  onglets à la main s'ils apparaissent.

Deuxième piège, noté dans `CLAUDE.md` : `npm run tauri -- build --no-bundle` ne refait
pas `ui/dist` (il n'y a pas de `beforeBuildCommand`). Sans `npm run build` d'abord,
l'application embarque l'ancienne interface.

### 4.2 Ce que disent les mesures

Application release, fenêtre cachée, 12 à 15 s par essai. Le premier lancement d'un
binaire neuf est écarté : une fois, il a donné 2,1 s au lieu de 0,57 s (antivirus).

| Dossier | CPU WebView2 | Tâche longue au démarrage | Liste | Affichage |
|---|---:|---:|---:|---:|
| dossier vide | 2,7 s | 68 ms | 18 ms | 19 ms |
| `D:\Basics` (517 entrées) | 3,1 s | 54 ms | 10 ms | 48 ms |
| `target\bench\gros` (3 030) | 2,6 s | 51 ms | 32 ms | 34 ms |

- **Le CPU de WebView2 et la tâche longue ne dépendent pas du dossier** : ils sont les
  mêmes pour un dossier vide. C'est le démarrage de WebView2 et du JavaScript. Les pistes
  notées à la pause (tuiles réactives, `shallowRef`, aperçu du premier fichier) n'avaient
  donc rien pour elles : abandonnées.
- **Seules les vignettes changent avec le contenu** : CPU de l'application 0,3 s →
  1,1 s, pointe de mémoire 38 → 163 Mo (les modules de vignettes de Windows chargés
  dans le processus).
- Avec `-GarderCache` (l'application **relancée** sur son cache disque), le premier
  écran est complet en **176 ms**, contre **570 ms** à froid. Le problème est donc la
  première ouverture d'un dossier, et ce qui reste refait à chaque lancement. (Dans une
  même session, une vignette déjà vue est en mémoire : revenir dans le dossier ne
  coûtait déjà presque rien.)

### 4.3 Le détail, vignette par vignette

Une ligne de trace par demande faite par un thread (`trace_job`, `thumbs.rs`) : type de
fichier, attente en file, durée du travail, résultat. Extrait de l'ouverture à froid
de `D:\Basics` :

```
vignette .pdf  : attente 288 ms, travail 18 ms, 148×192 vraie
vignette .pksz : attente 0 ms, travail 128 ms, 192×192 icône
vignette .     : attente 70 ms, travail 24 ms, 192×192 icône      (un dossier)
```

- Les **PDF** passent un par un (règle du jalon 16) : 20 à 130 ms chacun, d'où des
  attentes de 100 à 300 ms. Le total reste correct (570 ms pour l'écran) : la règle reste.
- Après relance, **les 176 ms restantes sont toutes des icônes** : 11 dossiers et un
  fichier sans vraie vignette (`.pksz`). Leurs images n'allaient **jamais** dans le
  cache disque (« une icône se refait vite »), donc elles étaient redemandées à Windows
  à chaque lancement : 8 à 30 ms pour un dossier, jusqu'à
  156 ms pour un `.pksz` (l'essai de vraie vignette raté, puis l'icône). Pendant ce
  temps, la tuile montre la petite icône de type, puis change d'aspect quand la grande
  arrive.

### 4.4 Les deux changements (`crates/app/src/thumbs.rs`)

| Changement | Détail |
|---|---|
| **Une image pour tous les dossiers ordinaires** | `thumb_key` : un dossier sans icône à lui a la clé `<taille>\|0\|dossier\|0\|`, partagée. `plain_folder` : Windows ne lit le `desktop.ini` d'un dossier (icône personnalisée, dossiers connus comme Téléchargements) que s'il porte l'attribut **lecture seule ou système** (`PathIsSystemFolder`) ; sans eux, son icône est celle de tous les dossiers. Un dossier à icône garde sa clé à lui. Avant, la clé d'un dossier contenait sa date, qui change à chaque fichier ajouté : une nouvelle demande à chaque fois. |
| **Une demande par clé** | Plusieurs tuiles qui partagent une clé (des dossiers) dans un même lot : un seul travail, la réponse est recopiée à chaque rang avec son propre chemin. |
| **Les icônes vont aussi sur le disque** | `icon_lasts`. Sauf pour un type qui a d'habitude une vraie vignette (`THUMBNAIL_EXPECTED` : PDF, images, vidéos, Office) : là, une icône est un échec passager (fichier ouvert dans Office et verrouillé, PDF illisible ce jour-là), réessayé au lancement suivant. Sauf aussi pour un fichier **dans le nuage** (`icons::cloud_only`) : une fois téléchargé, il aura une vraie vignette avec la même date, donc la même clé. |

Vérifié avec le vrai Windows (essai provisoire, retiré ensuite) : un dossier vide, un
dossier d'un fichier texte, un dossier d'images et quatre dossiers de Téléchargements
donnent **exactement la même icône** (mêmes octets). Les lecteurs (`C:\`, `D:\`) portent
l'attribut système : ils gardent leur icône à eux. D'un lancement à l'autre, Windows rend
l'icône de dossier en 14 330 ou 14 607 octets (rendu un peu différent, même dessin) : la
version gardée sur le disque peut donc être l'une ou l'autre.

Limites :
- si un module de vignettes est installé plus tard pour un type (un lecteur de `.pksz`,
  par exemple), l'icône gardée reste affichée tant que le fichier ne change pas, que le
  cache ne l'a pas évincée (256 Mo, les moins utilisées d'abord) ou qu'on ne l'a pas vidé
  depuis les réglages ;
- l'icône d'un type est gardée une fois **par fichier** (6 à 15 Ko chacune) : c'est le
  cache borné qui limite la place.

### 4.5 Mesures, avant et après

Sur **le portable** (i5-12450H, vérifié : batterie, châssis « Notebook »), `D:\Basics`,
vue grandes vignettes, 25 vignettes au premier écran. Mesure : de « dossier affiché » à
la dernière vignette reçue (nouvelle ligne de `mesure-explorateur.ps1`).

| Premier écran complet | Avant | Après |
|---|---:|---:|
| à froid (cache vidé) | 570 à 574 ms | **422 à 437 ms** (−25 %) |
| après relance (cache disque gardé) | 176 ms | **29 ms** (−84 %) |
| appels à Windows, après relance | 12 | **0** |
| CPU de l'application, après relance | 0,6 s | 0,3 s |
| pointe de mémoire, après relance | 50 Mo | 34 Mo |

Une dernière série, avec la règle `icon_lasts` et la machine plus chargée (démarrage
de WebView2 : 4,5 s de CPU au lieu de 2,7 s) : 736 ms à froid, **70 ms** après relance.
Ce sont les mêmes rapports, sur une machine plus lente à ce moment-là.

Défilement complet de `target\bench\gros` (3 030 fichiers, à froid, `-Defile`) : pire
écart entre deux pas 19 ms, aucun de plus de 50 ms, 43 vignettes produites (premier et
dernier écran).

### 4.6 Ce que ces mesures ne disent pas

- **Fenêtre cachée** : tout a été mesuré fenêtre cachée. La page y tourne (mises en
  page, `ResizeObserver`, images chargées par `ifimg`), mais **je n'ai pas vérifié**
  qu'elle y est dessinée comme dans une fenêtre visible, ni mesuré le décodage des
  images à l'écran. Le dessin dans la vraie fenêtre n'est donc pas mis hors de cause :
  il faudrait ton écran.
- **« À froid »** veut dire : cache d'IndexFiles vidé. Le cache de vignettes de Windows,
  lui, reste chaud. L'idée `SIIGBF_INCACHEONLY` n'a pas été essayée : les PDF, la plus
  grosse part, ne passent pas par lui (moteur `Windows.Data.Pdf`), et les icônes sont
  maintenant gardées par IndexFiles.
- **La machine** : c'est bien le portable, mais sa charge varie d'un moment à l'autre
  (les deux séries de 4.5) : comparer des essais faits à la suite, pas des journées.
- **Le scénario** : chaque essai lance l'application. Ouvrir Téléchargements dans une
  application déjà lancée évite le démarrage de WebView2, mais pas les vignettes.
- **Conclusion honnête** : à froid, le premier écran de Téléchargements arrive en une
  demi-seconde environ, et en quelques dizaines de millisecondes après une relance. Si
  l'ouverture te semble encore lente **à l'écran**, la cause n'est pas dans ce que je
  peux mesurer fenêtre cachée.

Pour mesurer toi-même (application installée **fermée**, zone de notification
comprise) :

```
powershell -File tools\mesure-explorateur.ps1 -Exe D:\App\IndexFiles\indexfiles-app.exe -Dossier <Téléchargements> -Donnees $env:TEMP\if-mesure -Secondes 15
powershell -File tools\mesure-explorateur.ps1 -Exe D:\App\IndexFiles\indexfiles-app.exe -Dossier <Téléchargements> -Donnees $env:TEMP\if-mesure -Secondes 15 -GarderCache
```

La ligne « dernière vignette … ms après » et les lignes `vignette .xxx : attente …` de
`$env:TEMP\if-mesure\trace.txt` disent où passe le temps.

## 5. Tests

- `core` : `names` (catalogue de tous les fichiers et dossiers, exclusions, filtres,
  dossier en portée ; mise à jour par chemins : dossier supprimé avec son contenu sans
  emporter `Cours2`, dossier apparu, fichier modifié gardé une fois ; parcours borné).
- `app` : `lister_chercher_dans_le_dossier` : un PNG non indexé et un dossier trouvés par
  leur nom, `is_known` contre `is_indexed`, exclusions, noms dans la fenêtre de recherche,
  dossier hors de l'index parcouru, **classeur ajouté puis supprimé suivi par le watcher**.
- `app` (vitesse) : `dossiers_partages_et_icones_sur_le_disque` (deux dossiers ordinaires :
  un seul travail et la même image ; un dossier en lecture seule garde la sienne ; un
  dossier créé ensuite ne coûte rien ; relancé, tout vient du disque, icônes comprises,
  sauf l'icône d'un PDF, réessayée) ;
  `perf_tests::liste_de_mesures` (`defile,vue=large` ; une vue inconnue est ignorée).
- `cargo fmt`, `cargo clippy --workspace --all-targets` sans avertissement,
  `cargo test --workspace` vert (305 tests), `npm run build` (vue-tsc) vert.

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
7. Vitesse : ouvrir Téléchargements en grandes vignettes, puis **quitter l'application**
   (zone de notification → Quitter), la relancer et rouvrir Téléchargements : tout le
   premier écran doit arriver d'un coup, dossiers compris (plus de petite icône qui
   change). Si l'explorateur rouvre un onglet `D:\Basics` ou `target\bench\gros` que tu
   n'as pas ouvert, il vient de mes essais (section 4.1) : le fermer.
8. Si l'ouverture te semble encore lente à l'écran : le dire, avec la mesure de la
   section 4.6 si possible (c'est la partie que je n'ai pas pu voir).
