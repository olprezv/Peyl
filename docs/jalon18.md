# Jalon 18 : plusieurs dossiers indexés, emplacement de l'index, et la suite

Demandé le 2026-11-15, en quatre parties menées l'une après l'autre (chacune sur sa
branche, vérifiée, puis fusionnée) :

1. **plusieurs dossiers indexés** dans un seul index, et **emplacement de l'index**
   réglable (sections 1 à 6) ;
2. la Corbeille de Windows dans l'explorateur ;
3. le presse-papiers de Windows ;
4. les filtres `taille:` et `dans:`, et la fenêtre de l'explorateur retenue.

Le format sur disque change pour la première partie : `MANIFEST` en **version 3**
(`store/manifest.rs`), segments inchangés (`VERSION` de `store/segment.rs` inchangée).

## 1. Plusieurs dossiers indexés

Jusqu'au jalon 17, un index portait sur **un** dossier : en indexer un autre
reconstruisait tout (`Rebuild::OtherRoot`). Maintenant, un index porte sur une **liste**
de dossiers (les « racines »), dans l'ordre des réglages. Une seule règle : **aucun
dossier n'est dans un autre** (`store::check_roots`, appelée à l'ouverture de
l'écrivain, par le CLI et par l'application avant d'enregistrer). Deux racines
imbriquées donneraient deux propriétaires au même fichier : laquelle parcourir,
laquelle appliquer aux exclusions, quoi retirer quand l'une disparaît ? La comparaison
ignore la casse sous Windows (`walk::starts_with_fs`).

| Avant (jalon 17) | Maintenant |
|---|---|
| `Index::open(dir, racine, ocr)` | `Index::open_roots(dir, &[racines], ocr)` ; `open` reste, pour une racine |
| `DiskIndex::root()`, `Index::root()` | `roots()`, et `root_of(chemin)` : la racine qui contient un chemin |
| autre dossier → reconstruction complète | dossier ajouté : parcouru ; dossier retiré : ses documents sont retirés ; **rien n'est relu** ailleurs |
| `sync(index, racine)` au démarrage | `sync_all(index)` : toutes les racines |

`Rebuild::OtherRoot` disparaît. Restent les reconstructions pour l'OCR changé, l'index
illisible ou d'un ancien format.

### 1.1 Le `MANIFEST` version 3

```text
"IXFMAN\r\n" · version u32 = 3 · génération u64
varint nombre de racines
  pour chacune : chemin (même codage que dans les segments)
u8 options · segments et suppressions (comme en version 2)
varint nombre de fichiers illisibles
  pour chacun : chemin ABSOLU · taille · date · raison
CRC-32
```

Deux changements seulement par rapport à la version 2 : la liste de racines, et des
chemins d'échecs absolus (un échec peut appartenir à n'importe quelle racine). Un
manifeste version 2 est **lu et converti** (une racine, échecs rendus absolus) ; le
manifeste suivant est écrit en version 3. Le test `lit_et_convertit_la_version_2` relit
des octets figés, produits par l'`encode` du jalon 17. Un programme du jalon 17 refuse un
manifeste version 3 **sans y toucher** (« format d'index inconnu (manifeste en version
3) ») : il faut réinstaller l'application et le CLI ensemble.

Un changement de racines suffit à écrire un manifeste (`commit_locked` compare
`state.roots` à celles du dernier manifeste), même si aucun document ne change : sinon
`snapshot().roots()` resterait l'ancienne liste.

### 1.2 Les segments : format inchangé, racine élargie

Un segment écrit sa « racine » une fois, puis les chemins relatifs à elle (jalon 2,
section 4.6). Avec plusieurs racines, un segment peut mêler des fichiers de plusieurs
dossiers (une fusion, une passe complète). Plutôt que de changer le format, la racine
écrite devient le **dossier commun** aux documents du segment (`segment::common_base`) :

- un ancêtre obtenu par `Path::parent()` est une tranche du chemin d'origine, donc
  `base.join(relatif)` redonne **exactement** le chemin (séparateurs compris) ;
- si les documents sont sur deux lecteurs (`C:\…` et `D:\…`), pas de dossier commun :
  racine vide, chemins absolus (`"".join(absolu)` les rend tels quels) ;
- un chemin qui ne se laisse pas rendre relatif exactement est écrit en entier.

L'écrivain passe une racine vide à `encode_into` et à `merge::merge` pour obtenir ce
comportement ; `store::save` (tests, jalons 2 à 4) garde l'ancienne. Les anciens
segments (racine = dossier indexé) se lisent tels quels, et `DiskIndex::assemble` ne
vérifie plus que tous les segments ont la même racine.

Vérifié avec le vrai binaire du jalon 17 : un index de `tests/fixtures/corpus` écrit par
lui, puis relu par le nouveau CLI, donne « 0 ajouté, 0 modifié, 8 inchangés » ; un second
dossier ajouté ne relit que son fichier.

### 1.3 La réconciliation (`sync.rs`)

- **Chaque chemin a sa racine** (`store::root_of`) : la casse du disque, les exclusions
  et la confiance dans la liste du dossier (`trust_listing`) se calculent par rapport à
  elle. Un chemin hors de toute racine est ignoré.
- **`sync_all`** réconcilie toutes les racines en une passe, et c'est **la seule** à
  retirer ce qui est hors de toutes les racines (`Index::outside_roots` : les documents
  et les échecs d'un dossier retiré des réglages). Un lot du watcher ne voit que ses
  chemins : il ne doit rien retirer d'autre.
- **Une racine introuvable** (disque débranché) n'est pas un dossier vide : elle est
  sautée, notée dans `SyncReport::failed`, et ses documents sont gardés. Si **toutes**
  sont introuvables, la passe échoue, comme avant (`dossier_disparu_ne_vide_pas_l_index`
  reste vert).

### 1.4 Le watcher et le catalogue des noms

- `Watcher::many(racines)` : un thread `ReadDirectoryChangesW` par racine, **un seul
  canal**. Une racine qui ne peut pas être surveillée (introuvable) est laissée de côté ;
  erreur seulement si aucune ne peut l'être. Un « tout reparcourir » devient `sync_all`.
  Le cache OCR est purgé racine par racine (`purge_cache` ne touche qu'aux entrées sous
  la racine qu'on lui donne).
- **Limites connues** : si la surveillance d'une racine s'arrête (clé USB retirée
  pendant que l'application tourne), `watch::run` s'arrête pour **toutes** les racines
  (état « erreur » ; rouvrir les réglages et enregistrer relance tout). Une racine
  introuvable au démarrage n'est pas surveillée avant la prochaine réouverture de l'index
  (réglages enregistrés, ou relance de l'application).
- Les racines de l'écrivain sont fixées à l'ouverture et lues **sans verrou**
  (`Index::roots`) : l'explorateur les demande à chaque navigation, et une validation
  tient l'état de l'écrivain pendant l'écriture du manifeste.
- `Catalog::scan_roots` et `Catalog::collect(&racines, …)` : le catalogue des noms couvre
  toutes les racines ; les bornes (`ScanLimits`) valent pour l'ensemble. Les racines ne
  s'emboîtant pas, le tri par chemin garde la propriété « le contenu d'un dossier est
  une plage contiguë ».

### 1.5 CLI

`indexfiles index <dossier>...` et `watch <dossier>...` acceptent plusieurs dossiers.
Ils **remplacent** ceux de l'index : un dossier de l'index qui n'est plus donné (par
exemple ajouté dans l'application, qui partage le même index) perd ses documents, et le
CLI le dit (« attention : « D:\Projets » n'est plus indexé… »). Avec plusieurs dossiers,
les chemins affichés sont complets (relatifs, ils seraient ambigus).

### 1.6 Application

- Réglages : `roots` (liste) remplace `root`. Un `settings.json` du jalon 17 est repris :
  son `root` devient le premier dossier, et n'est plus jamais réécrit
  (`Settings::normalized`, test `reglages_du_jalon_17`). **Aucun dossier ⇒ aucun index
  ouvert en écriture** : une passe sans racine retirerait tous les documents.
- Enregistrer : un dossier **nouveau** doit exister ; un dossier déjà indexé et
  introuvable peut rester (disque débranché). Casse du disque, doublons retirés,
  `check_roots`.
- Ajouter ou retirer un dossier ne reconstruit rien. Retirer demande confirmation (« ce
  dossier ne sera plus indexé… ses fichiers restent sur le disque ») ; changer l'OCR
  demande toujours la reconstruction.
- Résultats : le dossier affiché est relatif à la racine qui contient le fichier ; avec
  plusieurs racines, relatif à son **parent**, pour que le nom du dossier indexé reste
  visible (« Projets\robot »).
- L'explorateur montre chaque dossier indexé dans ses emplacements ; l'accueil par défaut
  prend ses cartes dans le premier.

## 2. Emplacement de l'index

L'index est dans `%LOCALAPPDATA%\IndexFiles\index`. Pour le mettre ailleurs (sur D:,
plus grand), on le **déplace** depuis les réglages (« Emplacement de l'index ·
Déplacer… »). Le nouveau dossier est écrit dans
`%LOCALAPPDATA%\IndexFiles\emplacement-index.txt` (module `store::location`) ; le CLI
(`default_index_dir`) et l'application (`Paths::index`) lisent le même fichier, ils
trouvent donc toujours le même index. Le fichier est en UTF-16LE sans BOM ni fin de
ligne, ce que l'installeur sait relire ; un fichier retouché à la main en UTF-8 est
accepté ; un chemin relatif est ignoré.

Le déplacement (`location::move_index`), dans cet ordre :

1. l'indexation est arrêtée (`Engine::move_index` appelle `shutdown`), puis le verrou
   `LOCK` de l'ancien index est pris : un `indexfiles watch` lancé à côté fait refuser le
   déplacement ;
2. la destination doit être vide ou absente, et ni dans l'ancien dossier, ni le
   contenir. Si le dossier choisi n'est pas vide, l'application vise un sous-dossier
   `IndexFiles` ;
3. les fichiers d'index **connus** sont copiés (`MANIFEST`, segments, `ocr-cache`) ;
4. la copie est **rouverte** (CRC de chaque segment vérifié à l'ouverture) et comparée à
   l'original (génération, nombre de documents). Un échec retire la copie : rien n'a
   changé ;
5. le nouvel emplacement est écrit (fichier temporaire, puis renommage). Revenir à
   l'emplacement par défaut retire le fichier ;
6. dans l'ancien dossier, seuls les fichiers que l'index crée sont supprimés, puis le
   dossier s'il est vide. **Un fichier inconnu n'est jamais touché.** Un fichier
   qu'on n'a pas pu supprimer est signalé (`Moved::leftover`) : une copie en trop,
   jamais un index perdu.

Puis l'index est rouvert, au nouvel emplacement si tout s'est bien passé, sinon à
l'ancien.

**Désinstallation** (`crates/app/installer-hooks.nsh`) : si la case « supprimer les
données » est cochée, le crochet lit `emplacement-index.txt` (`FileReadUTF16LE`) ; s'il
désigne un chemin complet (`X:\…`) qui contient un `MANIFEST`, il y supprime **seulement**
`MANIFEST`, `LOCK`, les segments et le cache OCR, puis le dossier s'il est vide. Jamais
de suppression récursive dans un dossier choisi par l'utilisateur. Le crochet n'a
**pas encore été compilé** (`npm run bundle` interrompu, mémoire insuffisante) et ne sera
**jamais exécuté** en essai : il se termine par la suppression de
`%LOCALAPPDATA%\IndexFiles`, le vrai profil.

## 3. Tests ajoutés (première partie)

| Test | Ce qu'il vérifie |
|---|---|
| `manifest::lit_et_convertit_la_version_2` | octets v2 du jalon 17 relus, convertis, réécrits en v3 |
| `store::racines_imbriquees_refusees` | imbriquées (dans les deux sens, casse ignorée), doublons, vide |
| `segment::dossier_commun_des_documents` | dossier commun, deux lecteurs → chemins absolus, aller-retour |
| `incremental::plusieurs_dossiers_indexes` | deux racines, lot du watcher, relecture, racine débranchée gardée, racine retirée sans rien relire, racines imbriquées refusées |
| `incremental::autre_dossier_ou_autre_ocr_reconstruit` | réécrit : un autre dossier ne reconstruit plus, rien n'est relu |
| `location::deplacer_puis_revenir` | aller et retour, cache OCR suivi, fichier inconnu laissé, fichier d'emplacement en UTF-16LE |
| `location::refus_sans_rien_toucher` | destination non vide, imbriquée, écrivain actif : rien ne bouge |
| `location::emplacement_ecrit_a_la_main` | UTF-8 avec BOM accepté, chemin relatif ignoré |
| `settings::reglages_du_jalon_17` | un `settings.json` du jalon 17 donne `roots` ; `root` n'est plus écrit |
| `engine::deux_dossiers_indexes` | deux dossiers, dossier du résultat, catalogue, retrait sans reconstruction |
| `engine::deplacer_l_index` | déplacement pendant l'indexation, reprise, refus vers un dossier non vide |

## 4. Comment l'essayer

```
cargo run -q -p indexfiles-cli -- index D:\Cours D:\Projets --index-dir %TEMP%\essai
cargo run -q -p indexfiles-cli -- search "mot" --index-dir %TEMP%\essai
cargo run -q -p indexfiles-cli -- index D:\Cours --index-dir %TEMP%\essai   # « D:\Projets n'est plus indexé »
```

Dans l'application (avec `INDEXFILES_DATA_DIR` vers un dossier temporaire d'abord) :
Réglages → « Ajouter un dossier… », Enregistrer ; puis « Retirer » (confirmation) ; puis
« Emplacement de l'index · Déplacer… » vers un dossier vide de D:.

**Attention** : une fois l'index passé en version 3, l'application installée (jalon 17)
ne sait plus le lire. Réinstaller avec l'installeur de ce jalon.

## 5. La Corbeille dans l'explorateur

Au jalon 17, le bouton « Corbeille » de l'accueil ouvrait celle de Windows. Il montre
maintenant son contenu dans IndexFiles (`ui/src/explorer/RecycleBin.vue`), à la place de
l'accueil : nom, emplacement d'origine, date de suppression, taille ; tri par colonne ;
sélection multiple ; **« Restaurer »**, et « Ouvrir dans Windows » pour le reste. **Pas
de « vider la Corbeille », pas de suppression définitive** (règle du projet).

### 5.1 Comment Windows range la Corbeille (`core/src/recycle.rs`)

Chaque lecteur a un dossier caché `X:\$Recycle.Bin`, et dedans un dossier par
utilisateur, nommé d'après son SID. Un élément supprimé y devient deux entrées de même
suffixe :

- `$R7ZO0P3.pdf` : le fichier (ou le dossier) lui-même, renommé ;
- `$I7ZO0P3.pdf` : une fiche de quelques centaines d'octets.

| Octets | Version 1 (Vista à 8) | Version 2 (Windows 10, 11) |
|---|---|---|
| 0..8 | `u64` version | `u64` version |
| 8..16 | `i64` taille (dossier : tout son contenu) | idem |
| 16..24 | FILETIME de suppression (100 ns depuis 1601) | idem |
| 24.. | chemin UTF-16, 260 caractères complétés de zéros | `u32` longueur en caractères, puis le chemin |

`parse_info` lit les deux versions et refuse une fiche abîmée (trop courte, version
inconnue, longueur absurde, chemin vide ou relatif) sans jamais paniquer ; une fiche de
plus de 128 Ko n'est pas lue. Une fiche sans son `$R…` (déjà restaurée) est ignorée sans
bruit ; une fiche illisible est signalée dans `problems`.

Seule la Corbeille de l'utilisateur courant est lue : son SID vient du jeton du
processus (`win32::current_user_sid` : `OpenProcessToken`, `GetTokenInformation`,
`ConvertSidToStringSidW`), sur chaque disque fixe ou amovible présent (pas les lecteurs
réseau ni les CD, parfois lents à répondre).

### 5.2 Restaurer

Restaurer, comme l'Explorateur : renommer `$R…` en son chemin d'origine (même volume :
un renommage, rien n'est copié), puis retirer la fiche `$I…`, devenue sans objet. Trois
règles en plus :

1. **Jamais d'écrasement.** Si le nom est pris, l'élément revient sous `rapport (2).pdf`
   (règle des conflits du jalon 11), et le renommage lui-même refuse de remplacer
   (`MoveFileExW` sans `MOVEFILE_REPLACE_EXISTING`) : un fichier créé entre le choix du
   nom et le renommage est protégé par le système ; on reprend alors un nom libre.
2. **Rien hors de la Corbeille.** L'interface ne passe qu'un identifiant (le chemin de la
   fiche), retrouvé dans une lecture **fraîche** des dossiers de la Corbeille : elle ne
   peut pas faire déplacer un fichier quelconque. Le chemin d'origine doit être sur le
   lecteur de cette Corbeille (lettre changée : refusé, « restaurer depuis la Corbeille
   de Windows ») et sans `..`.
3. **Rien de supprimé**, sauf la fiche `$I…` d'un élément déjà restauré.

Un dossier d'origine disparu est recréé ; un « dossier » d'origine devenu fichier fait
refuser la restauration (rien ne bouge). Après chaque restauration, `SHChangeNotify`
prévient le shell : une fenêtre de l'Explorateur ouverte sur la Corbeille ou sur le
dossier d'origine se met à jour. L'interface affiche un compte rendu par élément (« le
nom était pris, revenu sous … · Afficher », « dossier d'origine recréé », erreurs).

### 5.3 Tests

| Test | Ce qu'il vérifie |
|---|---|
| `recycle::fiche_version_2`, `fiche_version_1` | octets réels de Windows 11, version 1 sur 544 octets |
| `recycle::fiches_abimees` | trop courte, version inconnue, longueur absurde, chemin vide ou relatif, taille négative |
| `recycle::lire_un_faux_dossier_de_corbeille` | fiche orpheline ignorée, fiche abîmée signalée, tri par date |
| `recycle::restaurer_sans_ecraser` | nom pris → `(2)`, dossier recréé, identifiant en double, deuxième restauration sans effet |
| `recycle::refus`, `refus_d_un_autre_lecteur` | identifiant hors Corbeille, parent devenu fichier, `..`, autre lecteur : rien ne bouge |
| `recycle::lire_la_vraie_corbeille` (`--ignored`) | lecture seule de la vraie Corbeille : 15 éléments lus, aucun problème, sur ce portable |

Les tests travaillent sur un faux `$Recycle.Bin\<SID>` dans le dossier temporaire :
jamais sur la vraie Corbeille, sauf la lecture seule ci-dessus.

**À essayer** : Accueil → Corbeille ; restaurer un fichier envoyé à la Corbeille exprès
(Suppr dans l'explorateur), puis un deuxième dont le nom a été repris entre-temps.

## 6. Le presse-papiers de Windows

Au jalon 11, Copier/Couper/Coller restaient **internes** à IndexFiles : des fichiers
copiés dans IndexFiles ne se collaient pas dans l'Explorateur de Windows, ni l'inverse.
Ils passent maintenant aussi par le presse-papiers de Windows.

### 6.1 Les deux formats (`core/src/clipboard.rs`)

Copier des fichiers dans l'Explorateur dépose deux formats :

- **`CF_HDROP`** (n° 15) : un en-tête `DROPFILES` de 20 octets (`pFiles` = 20, point
  nul, `fNC` = 0, `fWide` = 1), puis les chemins complets en UTF-16, chacun terminé par
  un zéro, et un zéro de plus pour finir la liste. La forme verbatim (`\?\C:\…`) est
  retirée à l'écriture : l'Explorateur attend `C:\…`.
- **`Preferred DropEffect`** (format enregistré par son nom) : un `DWORD`, 1 pour
  Copier, 2 pour Couper. L'Explorateur écrit 5 (copier | lien) pour Copier : seul le
  bit « déplacer » **sans** « copier » donne un déplacement. Format absent ou illisible :
  copier, le plus prudent (rien ne disparaît de la source).

L'encodage et le décodage sont du code sûr, testé sur des octets (en-tête trop court,
`pFiles` hors limites, liste tronquée, forme ANSI en Windows-1252 : jamais de panique).
Les appels à Windows (`OpenClipboard`, `EmptyClipboard`, `SetClipboardData`,
`GetClipboardData`, `GlobalAlloc`…) sont dans `watch/win32.rs` : le presse-papiers ouvert
est refermé par un `Drop`, même sur erreur ; un bloc mémoire n'est libéré que s'il est
encore à nous (le système le garde après un `SetClipboardData` réussi) ; un presse-papiers
tenu par un autre programme est réessayé dix fois en une demi-seconde.

### 6.2 Qui l'emporte au Coller

`GetClipboardSequenceNumber` donne un numéro qui avance à **chaque** écriture, par
n'importe quel programme, sans ouvrir le presse-papiers.

- **Copier/Couper** dans IndexFiles écrivent les deux presse-papiers (l'interne et celui
  de Windows) et notent le numéro qui suit l'écriture. Si Windows refuse, le copier reste
  interne et le dit.
- **Coller** lit celui de Windows : s'il contient des fichiers et que son numéro a changé
  depuis le dernier Copier d'IndexFiles, ils ont été copiés ou coupés **ailleurs**, après :
  ils l'emportent. Sinon, le presse-papiers interne. Un texte copié entre-temps (« Copier
  le chemin ») n'a pas de fichiers : il n'efface pas le copier interne.
- **Coller des fichiers coupés** : comme Windows, une seule fois. Le presse-papiers est
  vidé, mais seulement si son numéro n'a pas bougé (`clear_if`, vérifié une fois ouvert :
  personne ne peut y écrire entre-temps).
- Le menu contextuel propose « Coller » aussi quand seuls des fichiers de Windows sont
  disponibles (`IsClipboardFormatAvailable`, sans ouvrir le presse-papiers).

Le collage passe par les transferts du jalon 11 : **jamais d'écrasement** (`x (2)`),
déplacement entre volumes sans perte (jalon 11).

### 6.3 Tests

Les tests unitaires de `clipboard.rs` portent sur les octets (aller-retour `DROPFILES`,
chemins verbatim et UNC, chemin vide sauté, décalage `pFiles`, forme ANSI, blocs abîmés, `DropEffect` 1, 2, 5,
absent). **Le vrai presse-papiers n'est jamais touché par les tests** :
`vrai_presse_papiers` est marqué `#[ignore]` et n'a pas été lancé (l'écran et le
presse-papiers sont ceux de l'auteur). Le faux presse-papiers de `tools/apercu-ui/mock.js`
sert aux rendus hors écran.

**À essayer** : copier deux fichiers dans IndexFiles, coller dans l'Explorateur de
Windows ; couper un fichier dans l'Explorateur, coller dans IndexFiles (il ne se recolle
pas une deuxième fois) ; copier un texte ailleurs entre deux, le Coller d'IndexFiles
garde ses fichiers.

## 7. Filtres `taille:` et `dans:`

`query/filter.rs`, appliqués au contenu comme aux noms (`names.rs`), tests dans
`core/tests/filters.rs` :

- `taille:>10mo`, `taille:<500ko`, `taille:2mo..20mo` ; `taille:10mo` seul : à peu près.
  Un filtre `taille:` (comme `type:`) écarte les dossiers de la recherche par nom.
- `dans:Maths` : un dossier **du chemin complet** dont le nom contient « maths »
  (minuscules, sans accents) ; `dans:"Web Prog"`, `-dans:Archives`. Le chemin complet
  plutôt que relatif à la racine : le filtre marche pareil avec plusieurs dossiers indexés
  et dans un dossier hors de l'index (`dans:Users` vise donc presque tout).

Aide : `indexfiles search --help` et l'aide de la fenêtre de recherche.

## 8. La fenêtre de l'explorateur retenue

L'explorateur se rouvre là où on l'a laissé : même position, même taille, agrandi s'il
l'était. Tout tient dans `<données>\fenetre.json` (`crates/app/src/window_place.rs`,
logique sans Tauri, testée seule) :

```json
{ "x": 200, "y": 150, "width": 1120, "height": 720, "maximized": false }
```

- **Pixels physiques**, ceux de Windows. Le constructeur de fenêtre de Tauri ne prend que
  des pixels logiques, dont la conversion dépend de l'écran d'arrivée (un portable à 125 %
  et un écran externe à 100 % ne donnent pas le même résultat). La fenêtre est donc créée
  **cachée**, placée (`set_position` puis `set_size` en pixels physiques), agrandie si
  besoin, puis montrée : aucun saut visible. La position d'abord : en arrivant sur un écran
  d'une autre échelle, Windows redimensionne la fenêtre, et la taille vient corriger après.
- `x`, `y` : coin haut gauche du **cadre extérieur** ; `width`, `height` : taille
  **intérieure** (ce que lisent et écrivent `outer_position` et `set_size`).
- **Place normale, pas agrandie.** À chaque `Moved` ou `Resized` de l'explorateur
  (`track_place`), la place est mise à jour en mémoire (`AppState::explorer_place`), sauf
  si la fenêtre est réduite (Windows la range alors en −32000, −32000) ou agrandie : dans
  ce cas seul `maximized` passe à vrai, et la place gardée est celle d'avant, celle que
  « Restaurer » retrouvera à la prochaine ouverture.
- **Piège de l'ordre des événements.** Dans tao (`event_loop.rs`, 0.37), `Moved` part de
  `WM_WINDOWPOSCHANGED`, **avant** `WM_SIZE`, qui seul note la fenêtre agrandie. Agrandie
  par la barre de titre, la fenêtre envoie donc d'abord un `Moved` où `is_maximized` est
  encore faux et où la taille est déjà celle de l'écran : retenu tel quel, ce rectangle
  serait devenu la place « normale », et « Restaurer » aurait rendu une fenêtre plein
  écran. Règle indépendante de l'ordre (`WindowPlace::covers_screen`) : un rectangle qui
  couvre la zone de travail de **son** écran (largeur à 16 px près, au moins 85 % de la
  hauteur, la barre de titre en moins) n'est jamais retenu comme place normale. Une
  fenêtre étirée à la main à la taille de l'écran garde donc la place d'avant.
- **Écrite rarement** : à la fermeture de l'explorateur (`Destroyed`) et à « Quitter »
  (`quit_app`, car `exit` ne détruit pas forcément les fenêtres une à une). Pas d'écriture
  à chaque pixel de déplacement. Écriture atomique (fichier `.tmp` puis renommage), comme
  `home.json`. Un arrêt forcé (gestionnaire des tâches) perd la dernière place, pas plus.
- **Relue aussi à la fermeture.** Une fenêtre cachée n'envoie ni `Moved` ni `Resized`
  (constaté : aucun événement en `--hidden --explorer`, même sans place retenue). La place
  est donc aussi relue directement sur la fenêtre à la demande de fermeture
  (`CloseRequested`) et à « Quitter », tant qu'elle existe : les événements ne servent
  qu'à connaître la place normale d'une fenêtre agrandie.
- **Écran débranché.** À l'ouverture, la place n'est reprise que si la **barre de titre**
  (bande de 32 px en haut) retombe sur la zone de travail d'un écran branché, sur au moins
  120 px de large et la moitié de sa hauteur (`WindowPlace::fits`) ; sinon, fenêtre centrée
  à la taille par défaut, comme avant. On peut donc toujours la saisir. Plus grande que
  cet écran (résolution baissée depuis), elle est ramenée à sa taille
  (`WindowPlace::clamped`). Un fichier abîmé,
  ou des valeurs absurdes (taille nulle, plus de 32 767 px, position réduite), sont ignorés.
- Lancée cachée (`--hidden --explorer`, pour les essais), la fenêtre est placée mais ni
  montrée ni agrandie : agrandir une fenêtre sous Windows la montre.

Tests (`window_place::tests`) : à l'écran ou non (bord droit, au-dessus de l'écran, écran
de gauche débranché, aucun écran), place réduite ou absurde, enregistrement puis relecture
(BOM toléré, `maximized` facultatif, fichier tronqué ignoré). Essai réel : application
lancée en `--hidden --explorer` avec un `fenetre.json` préparé dans
`INDEXFILES_DATA_DIR`, la trace dit `place retenue … à l'écran : true` : **seules la
lecture et la vérification contre les écrans ont été essayées**. Le suivi des déplacements
et l'écriture à la fermeture ou à « Quitter » n'ont **jamais tourné** : une fenêtre cachée
n'envoie pas d'événement, et fermer l'application proprement depuis un essai (`taskkill`
par nom) a été refusé, car cela aurait aussi touché l'application installée. **Rien n'a
été vu à l'écran** (pas de capture : l'écran est celui de l'auteur).

Pour l'essayer : ouvrir l'explorateur, le déplacer et le redimensionner, le fermer, le
rouvrir (zone de notification → « Explorateur ») ; recommencer agrandi ; puis quitter
l'application avec l'explorateur ouvert et la relancer.

## 9. Installeur, et ce qui reste

- **Installeur reconstruit** (`npm run bundle`, 3,3 Mo) :
  `target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`. Le crochet NSIS de la
  section 2 compile. L'installeur n'a pas été lancé : réinstaller est à faire par
  l'auteur, **avant** tout usage du nouveau CLI sur l'index réel (index v3, illisible par
  l'application du jalon 17).
- À essayer à l'écran : la fenêtre retenue (section 8), dont le suivi et l'écriture n'ont
  jamais tourné.
