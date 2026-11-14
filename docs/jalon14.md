# Jalon 14 : l'escalier d'intercalaires, les vignettes et l'accueil

Avis de l'auteur sur le jalon 13 (2026-11-14) : la refonte « ressemble trop à l'explorateur
de base ». Une nouvelle direction a été choisie **sur maquettes**, avant d'écrire une ligne
(page privée claude.ai : https://claude.ai/artifact/CPY4wTjis1Y771AXtRXgLo) :

- **validée : la planche « 3B + 3C », l'escalier d'intercalaires.** Le chemin est montré
  une seule fois, à gauche, en marches décalées dessinées comme les intercalaires d'un
  classeur ; à droite, une grille de grandes vignettes ;
- **rejetées : les colonnes en cascade** (illisibles dès qu'on descend profond) ;
- **demandée en plus : des aperçus pour tout type de fichier** (les vignettes de Windows
  pour tout, un aperçu complet quand c'est possible).

L'accueil en cartes par matière (planche « 1 bis ») et l'ambiance sombre « atelier » à
couleur par matière ont été codés avec, mais **n'ont pas été validés explicitement** : à
juger dans la vraie fenêtre.

Contrairement au jalon 13, ce jalon touche aussi le Rust : les vignettes et les pages de PDF
viennent de Windows (`indexfiles-core`), le service qui les produit et l'accueil éditable
vivent dans `indexfiles-app`. **Aucune dépendance nouvelle**, aucun appel réseau, format de
l'index inchangé.

## 1. Ce qui change à l'écran

| Avant (jalon 13)                         | Maintenant (jalon 14)                                  |
|------------------------------------------|--------------------------------------------------------|
| volet de gauche : accès direct, arbre    | **escalier d'intercalaires** (`Steps.vue`)             |
| fil d'Ariane en haut                     | le chemin n'apparaît qu'une fois : dans l'escalier     |
| liste détaillée                          | **grille de vignettes** (`Grid.vue`), la liste reste   |
| volet d'aperçu latéral (Alt+P)           | **aperçu en grand** (Espace, `Viewer.vue`)             |
| page « Ce PC » minimale                  | **accueil éditable** (`Home.vue`)                      |
| barre d'onglets toujours visible         | visible seulement à partir de deux onglets             |

Retirés : l'arbre (`Sidebar.vue`, `TreeItem.vue`, `tree.ts`), le volet d'aperçu
(`PreviewPane.vue`), le bouton Actualiser (le dossier affiché est déjà surveillé depuis le
jalon 10). La commande Rust `explorer_subdirs`, qui servait l'arbre, sert maintenant
l'escalier.

### 1.1 L'escalier d'intercalaires (`ui/src/explorer/Steps.vue`)

- **Une marche par niveau**, chacune un peu plus en retrait que la précédente (`indent()`),
  dessinée comme un intercalaire : arrondie à gauche, ouverte à droite. La première marche,
  « Ce PC », ramène à l'accueil.
- **Le dossier affiché est le plus grand intercalaire**, raccordé visuellement à la grille :
  c'est lui qu'on « ouvre ».
- **La couleur de la matière.** Si le chemin passe par un dossier de cours de l'accueil,
  les marches à partir de lui portent sa couleur sur le bord (variable CSS `--subject`,
  reprise par la grille et l'aperçu).
- **Sauter de côté.** Un clic sur le nom d'une marche y va ; un clic sur son chevron ouvre
  le menu de ses dossiers voisins (passer de `TD` à `TP` sans remonter). Le menu est gardé
  dans la fenêtre pour une marche tout en bas.
- **Profondeur.** Au-delà de 7 niveaux, les marches du milieu se replient en une seule
  (« … 3 niveaux »), qui ouvre le même menu.
- **« Aussi dans … »** : sous l'escalier, les autres dossiers du dossier parent, pour
  remplacer l'arbre dans l'usage le plus courant.
- **Glisser-déposer** : on peut déposer des fichiers sur une marche (copie ou déplacement,
  mêmes règles qu'au jalon 11 : jamais d'écrasement).

### 1.2 La grille de vignettes (`ui/src/explorer/Grid.vue`)

- Deux tailles (grandes, petites) et la liste détaillée, au choix dans la barre du haut ;
  le choix est retenu (`localStorage`, comme les options du jalon 11). Le tri passe dans la
  barre quand la grille est affichée.
- **Mêmes données et mêmes événements que la liste** (`FileList.vue`) : l'explorateur garde
  la sélection, le curseur, le clavier, le menu contextuel, le renommage (F2, nom sans
  l'extension sélectionné) et le glisser-déposer. La grille ne dit qu'une chose de plus :
  son nombre de colonnes (`columns()`), pour que ↑ et ↓ sautent une rangée.
- **Virtuelle** : seules les rangées visibles, plus une marge, existent dans la page ; seules
  les tuiles visibles demandent leur vignette. Un dossier de 20 000 fichiers ne crée pas
  20 000 tuiles.
- Une **vraie vignette** est posée comme une feuille (ombre, cadre) ; sans vignette, la
  grande icône de Windows est montrée plus petite que le cadre, pour qu'on voie d'un coup
  d'œil ce qui a un contenu affichable.

### 1.3 L'aperçu en grand (`ui/src/explorer/Viewer.vue`)

Espace l'ouvre sur le fichier sous le curseur, Échap le ferme, Entrée ouvre le fichier.

- **PDF** : feuilleté page par page (← →, Page préc./suiv., molette), avec les vignettes des
  pages voisines. Entrée l'ouvre **à la page affichée** (mécanisme de « bonne page » du
  jalon 11). La molette d'un pavé tactile envoie des dizaines d'événements par geste : ils
  sont cumulés, au plus une page toutes les 250 ms.
- **Image** : affichée en entier.
- **Autres fichiers** : la vignette de Windows en grand et, s'il y en a, le début du texte
  (le même extrait que l'ancien volet d'aperçu).
- ↑ et ↓ passent au fichier voisin sans fermer l'aperçu. Son clavier est prioritaire sur
  celui de l'explorateur.

### 1.4 L'accueil (`ui/src/explorer/Home.vue`)

Trois sections : **Ce PC** (dossiers principaux et lecteurs, avec leurs jauges), **les
dossiers de cours** en cartes (couleur de la matière, nombre de fichiers, fichiers récents),
et **les fichiers modifiés récemment** pris dans ces cartes.

« Modifier l'accueil » rend tout éditable : ajouter (boîte de choix de dossier), retirer,
déplacer, renommer l'étiquette, choisir la couleur dans la palette, renommer le titre de la
section (« Mes cours »). Clic droit sur un dossier dans l'explorateur : « Épingler à
l'accueil ». « Rétablir l'accueil d'origine » efface les modifications, après confirmation. **Retirer un dossier
de l'accueil ne touche jamais au disque, et renommer son étiquette ne renomme pas le
dossier.** On peut aussi déposer des fichiers sur une carte (copie ou déplacement).

### 1.5 L'ambiance « atelier »

Les jetons de couleur du jalon 13 (`ui/src/style.css`) quittent le cahier et l'ardoise pour
des gris neutres d'atelier (clair et sombre), où la couleur vive est celle de la matière
(`--subject`). Jetons nouveaux : `--deep` (fond de la grille), `--chip` (boutons pleins,
vignettes vides), `--thumb` (fond d'une vignette). Le reste du système ne change pas : thème
clair/sombre de Windows suivi, polices de Windows seulement (Bahnschrift, Sitka).

## 2. Les vignettes de Windows (`core/src/icons.rs`, `core/src/watch/win32.rs`)

**Pourquoi Windows et pas une bibliothèque.** L'auteur veut un aperçu de *tout* type de
fichier. Aucune bibliothèque ne lit à la fois les PDF, Office, les images, les vidéos et la
3D ; Windows, lui, sait déjà : c'est la vignette que montre l'Explorateur. Elle est demandée
par `IShellItemImageFactory::GetImage` (shell32), en FFI écrite à la main comme le reste de
`win32.rs`. Chaque bloc `unsafe` porte son commentaire `SAFETY`.

**Le chemin.**

1. `icons::thumbnail(path, size)` rend le chemin canonique sans le préfixe `\\?\` (le shell
   refuse `..` et les chemins verbatim ; `\\?\UNC\` redevient `\\serveur\...`).
2. Un PDF passe par le moteur PDF de Windows (section 3) : Windows n'a pas de module de
   vignettes PDF par défaut, `GetImage` n'en rendrait que l'icône.
3. Sinon, `SHCreateItemFromParsingName` donne l'objet du fichier, puis
   `GetImage(SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY)` demande une
   vraie vignette. Sans vignette, un second appel avec `SIIGBF_ICONONLY` donne la grande
   icône (`real = false`).
4. La bitmap rendue (`HBITMAP`) est lue par `GetDIBits` en 32 bits, lignes de haut en bas,
   puis supprimée (elle appartient à l'appelant).
5. `bgra_to_rgba` : Windows rend du BGRA, parfois prémultiplié. Sans alpha du tout (une
   photo), l'image est opaque ; si aucune couleur ne dépasse l'alpha (une icône), elle est
   prémultipliée et on divise. Puis l'encodeur PNG du jalon 11 (`core/src/png.rs`).

**Deux cas où l'on ne lit jamais le contenu.**

- **Les fichiers dans le nuage** (OneDrive « à la demande ») : `GetFileAttributesW` et les
  attributs `OFFLINE`, `RECALL_ON_OPEN`, `RECALL_ON_DATA_ACCESS`. Demander leur vignette les
  téléchargerait : c'est un appel réseau que l'outil n'a pas le droit de provoquer. Ils
  n'ont que leur icône, et un PDF dans le nuage n'est jamais rendu.
- **Les dossiers** : la vignette d'un dossier lit les fichiers qu'il contient. Icône seule.

**Ce que ça implique.** Les modules de vignettes sont ceux **installés sur la machine**
(Office, lecteur vidéo…). Ils tournent en local, souvent hors du processus (`dllhost`) ;
l'outil ne fait que les appeler. Un type sans module montre son icône.

## 3. Les pages de PDF (`Windows.Data.Pdf`)

Windows 10 et 11 contiennent un moteur PDF (celui d'Edge), exposé en WinRT par
`Windows.Data.Pdf`. Il dessine n'importe quelle page en PNG. Il est appelé **sans la crate
`windows`** (pas de dépendance nouvelle) : les interfaces WinRT sont des interfaces COM, dont
on appelle les méthodes par leur rang dans la table, relevé dans les en-têtes du SDK
(`windows.data.pdf.h`, `asyncinfo.h`, `objidlbase.h`). Rangs 0 à 2 : `IUnknown` ; 3 à 5 :
`IInspectable` ; ensuite, les méthodes propres.

```
CreateRandomAccessStreamOnFile (shcore)      → IRandomAccessStream, en lecture
PdfDocument.LoadFromStreamAsync (statique)   → IPdfDocument (+ nombre de pages)
IPdfDocument.GetPage(n)                      → IPdfPage
IPdfPage.RenderWithOptionsToStreamAsync      → PNG dans un InMemoryRandomAccessStream
CreateStreamOverRandomAccessStream (shcore)  → IStream, lu par Seek/Read
```

- **Pourquoi pas `StorageFile`** : son ouverture est elle-même asynchrone et demande plus
  d'interfaces ; `CreateRandomAccessStreamOnFile` ouvre le fichier directement.
- **L'asynchrone sans exécuteur.** `wait_async` interroge `IAsyncInfo::Status` toutes les
  2 ms. Le thread est en COM « multithread » (`MtaScope`) : les opérations se terminent sur
  le pool de Windows, pas dans une boucle de messages qu'on n'a pas. Au-delà de 15 s (PDF
  énorme ou abîmé), `Cancel` et abandon.
- **La taille.** `IPdfPageRenderOptions` reçoit la largeur ou la hauteur voulue (selon
  l'orientation de la page), pour tenir dans le carré demandé.
- **Ressources.** Chaque référence COM est une `Com(*mut c_void)` qui appelle `Release` à sa
  destruction ; les `HSTRING` (noms des classes WinRT) sont libérées de même. `Com::method`
  est `unsafe` : la signature passée doit être exactement celle de ce rang.
- **Échecs** (PDF protégé par mot de passe, illisible, page absente) : `None`, sans panique.
  La vignette retombe alors sur l'icône.

Deux DLL nouvelles dans `win32.rs`, toutes deux livrées avec Windows : `runtimeobject`
(`RoActivateInstance`, `RoGetActivationFactory`, `WindowsCreateString`) et `shcore` (les
deux fonctions de flux).

**Mélange des modes COM.** Le même thread demande des vignettes au shell (COM
« appartement », `ComScope`) et des pages au moteur PDF (COM « multithread »). Chaque appel
initialise COM pour sa durée seulement et le libère à la fin ; un mode déjà choisi pour le
thread (`RPC_E_CHANGED_MODE`) n'est pas libéré par erreur.

## 4. Le service de vignettes (`crates/app/src/thumbs.rs`)

Une vignette fait lire le fichier par Windows, et un dossier ouvert en demande des dizaines.
Le service doit donc rester léger (contrainte du projet) et ne pas travailler pour rien.

- **Un seul thread de travail**, en priorité basse CPU et disque
  (`watch::background_thread`, comme l'indexation). Les commandes Tauri envoient leurs
  demandes dans un canal et attendent la réponse.
- **Les générations.** Chaque demande de vignettes porte un numéro. L'interface l'augmente
  quand elle change de dossier ; le Rust garde le plus haut vu (`fetch_max`). Une demande
  plus ancienne encore en file est **sautée sans lire le disque** (`skipped: true`) :
  traverser dix dossiers vite ne fait pas calculer les vignettes des neuf premiers. Les
  pages de PDF, elles, ne sont jamais périmées (génération maximale) : on les demande une
  par une dans l'aperçu.
- **Le cache.** Clé : `taille|page|longueur|date de modification|chemin` (page 0 pour une
  vignette). Un fichier modifié change de clé et refait son image ; un fichier disparu n'a
  pas de clé (rien n'est demandé). Valeur : l'image en `data:image/png;base64,…`, prête à
  envoyer. Budget de **40 Mo** de texte ; au-delà, les plus anciennes entrées partent (ordre
  d'arrivée, `VecDeque`). Une image de plus d'un quart du budget n'est pas gardée.
- **Taille** bornée entre 16 et 1600 pixels de côté (`MAX_SIZE`) ; `GetImage` est lui-même
  limité à 1024 (`MAX_THUMBNAIL`).

Commandes : `explorer_thumbnails(generation, paths, size)` (journalisée avec
`INDEXFILES_TRACE=1` : nombre demandé, nombre d'images, durée) et
`explorer_pdf_page(path, page, size)`.

## 5. Côté interface : `ui/src/explorer/thumbs.ts`

Partagé par la grille, l'accueil et l'aperçu.

- Les tuiles visibles appellent `request(path, stamp, size)` sans attendre ; un objet
  réactif `thumbs` se remplit au fil des réponses.
- **Lots de 6**, de la même taille, **les plus récentes d'abord** : en faisant défiler, les
  tuiles qui viennent d'apparaître passent avant celles déjà sorties de l'écran.
- `nextGeneration()` au changement de dossier. **La génération part de `Date.now()`** et
  ne recule jamais : la fenêtre de l'explorateur peut être fermée puis recréée (nouveau
  JavaScript, compteur remis à zéro), alors que le Rust garde la plus haute génération vue.
  Un compteur partant de 1 aurait vu toutes ses demandes sautées après une réouverture
  (bogue trouvé et corrigé pendant le jalon, commit `f50dd38`).
- Cache de l'interface borné à environ **48 Mo** de texte `data:`, clé
  `taille|date|chemin`.
- Réglage « vignettes » coupé : `forget()` vide tout, la grille ne montre que les icônes.

## 6. L'accueil éditable (`crates/app/src/home.rs`)

- **`home.json`, à part de `settings.json`.** La fenêtre des réglages réécrit ses réglages en
  entier : si l'accueil y vivait, enregistrer les réglages écraserait une modification faite
  entre-temps depuis l'explorateur. Deux fichiers, deux écrivains, aucun écrasement.
- **Calculé tant qu'il n'est pas modifié.** Sans fichier, l'accueil est construit à chaque
  fois : les dossiers connus de Windows (Bureau, Documents, Téléchargements, Images, Vidéos,
  Musique) et, comme dossiers de cours, les sous-dossiers du dossier indexé (au plus 12, tri
  naturel, sans les cachés ni ceux qui commencent par un point ; le dossier indexé lui-même
  s'il n'en a pas). Dès la première modification, `home.json` est écrit et fait foi.
- **Enregistrement atomique** : écrit dans `home.json.tmp`, puis renommé. BOM UTF-8 toléré à
  la lecture (fichier retouché dans le Bloc-notes).
- **`cleaned()`** : chemins relatifs retirés, au plus 40 dossiers par section, étiquettes
  coupées à 80 caractères (vides → nom du dossier), couleurs autres que `#rrggbb` retirées,
  titre vide → « Mes cours ». Un fichier illisible est ignoré : l'accueil calculé le
  remplace.
- **Couleurs** : une palette de 8 (`PALETTE`), distinctes aussi par la luminosité, lisibles
  sur les deux fonds. Sans couleur choisie, un dossier prend celle de son rang.
- **Les cartes** (`home_card`) appellent `browse::summarize` (`indexfiles-core`) : un
  parcours en largeur **borné à 4 000 entrées lues**, parce qu'un dossier épinglé peut être
  `C:\`. Il saute les dossiers cachés et système, les liens, et les exclusions habituelles
  (`.git`, `node_modules`…) ; il garde les N fichiers les plus récents sans tout trier.
  Budget atteint : `truncated`, et la carte dit « plus de N fichiers ». Le dossier demandé
  illisible est une erreur ; un sous-dossier illisible est seulement sauté.

Commandes : `home_get`, `home_save(config)`, `home_reset`, `home_card(path, recent)`.

## 7. Les réglages

Deux cases nouvelles dans la fenêtre des réglages (`settings.rs`, `SettingsView.vue`) :

- **Vignettes pour tous les fichiers** (`previews.thumbnails`) ;
- **Aperçu en grand (touche Espace)** (`previews.full`).

Les deux sont activés par défaut, y compris pour un ancien `settings.json` qui ne les
connaît pas (`#[serde(default)]`, testé) ; un champ manquant prend sa valeur par défaut.

`pick_folder` attache maintenant sa boîte de dialogue à la fenêtre qui l'a demandée (les
réglages, ou l'accueil de l'explorateur), qui reprend le focus ensuite : avant, choisir un
dossier depuis l'accueil faisait surgir la fenêtre de recherche.

## 8. Comment c'est vérifié

- **Tests** : 276 verts (`cargo test --workspace`), 3 ignorés (sondes manuelles). Nouveaux :
  - `icons::vignette_d_un_fichier_et_d_un_dossier` : PNG valide pour un `.txt` et un dossier,
    `None` pour un fichier absent ;
  - `thumbs::vignette_et_page_de_pdf` : vraie vignette d'un PDF des fixtures, page 0 rendue,
    page 999 absente, demande d'une génération périmée sautée ;
  - `thumbs::cache_borne` : budget tenu, plus anciennes parties ;
  - `home::calcule_puis_enregistre`, `nettoyage_et_couleurs`, `carte_d_un_dossier` ;
  - `browse::resume_borne_et_recents` (budget, `node_modules`, ordre des récents) ;
  - réglages : un ancien fichier sans `previews` les active.
- **Sonde manuelle** pour regarder les images produites :
  `cargo test -p indexfiles-core ecrire_vignettes -- --ignored --nocapture` écrit les
  vignettes d'un dossier (variable `VIGNETTES`, sinon `tests/fixtures/office`) en PNG dans
  `target/vignettes`, avec taille, poids, vignette ou icône, et durée.
- **Le vrai pont** (application de debug, `--hidden --explorer tests\fixtures\corpus\cours`,
  `INDEXFILES_DATA_DIR` temporaire, `INDEXFILES_TRACE=1`) : liste, dossiers voisins de
  l'escalier, icônes et vignettes répondent ; la page de garde de `signal.pdf` arrive en
  189 ms, génération partie de `Date.now()` :

  ```
  explorer_list …\corpus\cours : 1 entrée(s)
  explorer_subdirs …\corpus : 6 dossier(s)
  explorer_icons : 1 demandée(s), 1 image(s)
  explorer_thumbnails #1794687061562 : 1 demandée(s), 1 image(s), 189 ms
  ```

  Même essai sur `tests\fixtures\office` (un DOCX, un PPTX, vignettes du shell) :
  `explorer_thumbnails #1794687262974 : 2 demandée(s), 2 image(s), 474 ms`. La génération
  du second lancement est plus haute que celle du premier : la fenêtre recréée n'est pas
  sautée.
- **Rendus hors écran** (`tools/apercu-ui/rendre.sh`, Chrome headless, faux pont,
  données inventées) : `mock.js` sait maintenant servir un faux accueil, de fausses vignettes
  et de fausses pages de PDF ; nouvelles scènes pour l'accueil, la grille, l'escalier
  profond et l'aperçu en grand.

**Rien n'a été vu dans la vraie fenêtre** : l'écran est celui de l'auteur. Le pont réel est
vérifié, l'apparence ne l'est que par les rendus hors écran.

## 9. Comment tester

1. Réinstaller avec le nouvel installeur
   (`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`, voir `docs/jalon12.md`,
   section 5), ou lancer `npm run app` depuis `ui/`.
2. Ouvrir l'explorateur : on arrive sur l'**accueil**. Vérifier les jauges des lecteurs, les
   cartes des dossiers de cours (nombre de fichiers, récents). « Modifier l'accueil » :
   ajouter un dossier, changer sa couleur, renommer son étiquette, le déplacer, le retirer ;
   fermer et rouvrir la fenêtre : tout est gardé. « Rétablir l'accueil d'origine ».
3. Ouvrir un dossier de cours profond : l'**escalier** montre le chemin, teinté de la
   couleur de la matière. Cliquer sur un chevron : les dossiers voisins. Descendre à plus de
   7 niveaux : les marches du milieu se replient.
4. Dans un dossier de PDF, de documents Office et de photos : **vignettes** (grandes,
   petites), puis la liste. Faire défiler vite un gros dossier : les vignettes visibles
   arrivent d'abord. Traverser plusieurs dossiers d'affilée : pas d'attente accumulée.
5. **Espace** sur un PDF : feuilleter (← →, molette, pavé tactile), Entrée l'ouvre à la page
   affichée. Espace sur une image, sur un `.md` (vignette + texte). ↑ ↓ : fichier voisin.
6. Un fichier OneDrive « disponible en ligne uniquement » : il garde son icône et **n'est pas
   téléchargé** (il ne doit pas passer en « disponible sur cet appareil »).
7. Réglages : couper les vignettes (icônes seules), couper l'aperçu en grand.

## 10. Ce qui n'a pas été fait (et la suite proposée)

- **Juger la direction dans la vraie fenêtre**, en particulier ce qui n'a pas été validé sur
  maquette : l'accueil en cartes et l'ambiance « atelier ».
- **Pas de cache de vignettes sur le disque** : elles sont refaites à chaque lancement
  (Windows garde lui-même un cache, `thumbcache_*.db`, ce qui rend la seconde demande
  rapide, sauf pour les PDF, rendus par nous). Un cache disque borné serait la suite
  naturelle si l'ouverture d'un gros dossier de PDF paraît lente.
- **Un seul thread de vignettes** : un PDF lent (jusqu'à 15 s) retarde les suivantes.
- **L'aperçu en grand ne montre pas les documents Office en entier** (seulement la
  vignette de Windows et le texte extrait). Un aperçu complet demanderait les modules
  d'aperçu de Windows (`IPreviewHandler`), qui s'affichent dans une fenêtre native, pas dans
  la WebView.
- **Vidéos et sons** : vignette seulement, pas de lecture.
- Pistes déjà notées et toujours ouvertes : `docs/jalon11.md`, section 11 (plusieurs dossiers
  indexés, presse-papiers de Windows, transferts visibles après réouverture, filtres
  `taille:` et `dans:`), `docs/jalon12.md`, section 8 (emplacement de l'index, taille de la
  fenêtre retenue, numéro de version).
