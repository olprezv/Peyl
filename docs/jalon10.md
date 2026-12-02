# Jalon 10 : l'explorateur de fichiers

Statut : **terminé**. IndexFiles n'est plus seulement une fenêtre de recherche : une
deuxième fenêtre, ordinaire celle-là, **parcourt tous les lecteurs** comme l'Explorateur de
Windows, montre pour chaque fichier **ce que l'index en sait**, et **cherche dans le dossier
affiché** (par le nom et par le contenu). Elle renomme, crée des dossiers et envoie à la
Corbeille, **sans jamais écraser ni supprimer définitivement** (une réserve, qui repose
sur la documentation de Microsoft : section 13). Format sur disque **inchangé**.

Les trois décisions prises au début du jalon :

| Question | Choix |
|---|---|
| Quelles opérations ? | Lecture, plus les opérations sûres : renommer, nouveau dossier, Corbeille. Pas de copier/coller ni de glisser-déposer. |
| Que peut-on parcourir ? | Tous les lecteurs. La recherche reste limitée au dossier indexé. |
| Où vit l'explorateur ? | Une deuxième fenêtre (barre des tâches, bordures, ne se cache pas au clic ailleurs). La fenêtre de recherche ne change pas. |

---

## 1. En bref

- **Cœur** (`core/src/browse.rs`, nouveau) : lister un dossier, trier comme l'Explorateur
  (tri « naturel », écrit de zéro), fil d'Ariane, noms valides pour Windows, renommer sans
  écraser, créer un dossier, Corbeille, lecteurs, dossiers connus, et l'état de chaque
  fichier vis-à-vis de l'index (`Coverage`).
- **Requêtes** : `search_top_in` limite une recherche à un dossier **avant** le classement ;
  `query::names::by_name` trouve les documents par leur nom.
- **Surveillance** : `Watcher::shallow` surveille un seul dossier, sans ses sous-dossiers.
- **API Windows** : huit fonctions de plus dans `watch/win32.rs` (le seul fichier où le
  code `unsafe` est permis), dont `SHFileOperationW` pour la Corbeille.
- **Application** : `crates/app/src/explorer.rs` (sans Tauri, testé), onze commandes de
  plus, une fenêtre `explorer` créée à la demande et détruite à la fermeture.
- **Interface** : `ui/src/explorer/`, cinq composants, liste virtuelle (33 000 entrées
  sans ralentir), tout au clavier.
- **249 tests** (229 avant), tous verts ; un test de plus, lancé à la main, met de vrais
  fichiers dans la Corbeille.

---

## 2. Vue d'ensemble

```
 Fenêtre « explorer » (Vue)                     Rust, sans Tauri                      Disque / Windows
 ──────────────────────────                     ────────────────                      ────────────────
 ExplorerApp ── explorer_list ──────────► explorer::list ──► browse::list_dir ──────► FindNextFileW
   │                                          │          └─► Engine::coverage ─────► index (instantané)
   │           explorer_search ───────► Engine::search_in ──► search_top_in, names::by_name
   │           explorer_preview ──────► explorer::preview ──► extract_file (sans OCR) / image → data:
   │           explorer_rename … ─────► browse::rename / create_dir / recycle ──────► MoveFileExW, SHFileOperationW
   │
   └◄── « dir-changed » ◄── FolderWatch ◄── Watcher::shallow ◄───────────────────── ReadDirectoryChangesW
```

L'explorateur n'a pas de modèle à lui : **le disque est la référence**. Chaque navigation
relit le dossier (quelques millisecondes, section 12), et un changement sur le disque fait
relire le dossier affiché. L'index, lui, n'est que **lu** : l'explorateur ne l'écrit jamais.
Un fichier renommé ou envoyé à la Corbeille depuis l'explorateur est vu par le watcher du
jalon 5, comme s'il avait été renommé ailleurs.

---

## 3. Le module `browse` (cœur)

Rien dans ce module ne dépend d'une interface : un autre programme pourrait s'en servir.
C'est la règle posée depuis le jalon 6 pour garder la voie de l'explorateur ouverte.

### 3.1 Lister un dossier : `list_dir`

```rust
pub struct Entry {
    pub name: String,        // tel que le disque l'écrit
    pub valid_name: bool,    // faux : UTF-16 mal formé, nom affiché avec des « � »
    pub path: PathBuf,       // le vrai chemin, toujours exact
    pub kind: EntryKind,     // Dir ou File
    pub size: u64,           // 0 pour un dossier
    pub modified_ns: u64,    // nanosecondes depuis 1970
    pub hidden: bool,        // attribut « caché »
    pub system: bool,        // attribut « système »
    pub link: bool,          // lien symbolique ou jonction
}
```

- **Une seule lecture par dossier.** Sous Windows, `DirEntry::metadata` rend les
  informations que `FindNextFileW` a déjà lues en parcourant le dossier : aucun accès de plus
  par fichier. C'est ce qui permet de lire les 32 898 entrées de `C:\Windows\WinSxS` en
  90 ms.
- **Les liens ne sont pas suivis**, mais un lien vers un dossier est un dossier : la
  bibliothèque standard dit `is_dir() == false` pour un lien, d'où la lecture de l'attribut
  `FILE_ATTRIBUTE_DIRECTORY` à la place. On peut entrer dans une jonction (`Mes documents`
  dans le profil) ; Windows refuse souvent l'accès, et l'erreur est affichée.
- **Rien ne panique.** Un dossier illisible rend une erreur ; une entrée illisible
  (supprimée pendant la lecture) est comptée dans `unreadable`, et la lecture continue.
- **Les noms non Unicode** (rares : UTF-16 mal formé, possible sous NTFS) sont gardés dans
  `path`, exact, mais leur texte affiché ne permet pas de les retrouver. L'interface refuse
  alors de les ouvrir ou de les renommer plutôt que de viser un autre fichier.

### 3.2 Trier comme l'Explorateur : `natural_cmp`

L'Explorateur range `cours 2` avant `cours 10` ; un tri alphabétique ferait l'inverse. La
comparaison est écrite de zéro :

1. les deux noms sont mis en minuscules et sans accents, **une fois par entrée** (`NameKey`,
   calculée avant le tri : 33 000 noms donnent 33 000 clés, au lieu de deux par
   comparaison, soit près d'un million pour un tri) ;
2. on avance dans les deux noms en même temps ; deux suites de chiffres sont comparées
   **par leur valeur**, sans conversion en entier (`9999999999999999999999` ne déborde pas) :
   d'abord le nombre de chiffres sans les zéros de tête, puis les chiffres eux-mêmes, et à
   valeur égale `7` avant `007` ;
3. le reste est comparé octet par octet (l'UTF-8 garde l'ordre des caractères) ;
4. deux noms égaux une fois pliés (`Ecole`, `école`) sont départagés par le nom d'origine,
   pour un ordre stable.

`sort_entries` met les **dossiers d'abord** dans les deux sens (comme l'Explorateur), puis
trie par la colonne choisie (nom, date, taille, type), le nom départageant les égalités.

### 3.3 Les noms que Windows accepte : `validate_name`

Refusés, avec la raison en français : nom vide, `< > : " / \ | ? *` et caractères de
contrôle, point ou espace final (Windows les retirerait sans le dire), noms réservés
(`CON`, `PRN`, `AUX`, `NUL`, `COM1` à `COM9`, `LPT1` à `LPT9`, **avec ou sans extension** :
`nul.txt` aussi), plus de 255 caractères. `..` et `a\b` sont refusés par ces mêmes règles :
un renommage ne peut pas déplacer un fichier dans un autre dossier.

### 3.4 Renommer sans jamais écraser : `rename`

`std::fs::rename` appelle `MoveFileExW` avec `MOVEFILE_REPLACE_EXISTING` : renommer
`a.txt` en `b.txt` **écraserait** `b.txt` sans rien dire. `browse::rename` vérifie donc
d'abord que la cible n'existe pas. Exception : un changement de **casse seule**
(`cours.pdf` → `Cours.pdf`), où la « cible » est le même fichier.

Limite assumée : entre la vérification et le renommage, un autre programme pourrait créer
le même nom (une fenêtre de quelques microsecondes). Un renommage vraiment atomique sans
remplacement existe (`MoveFileExW` sans le drapeau), mais demanderait une fonction de plus
en FFI ; le cas est noté (section 13). **Corrigé au jalon 11** : le renommage passe
maintenant par `MoveFileExW` sans remplacement (`docs/jalon11.md`, section 3.3).
### 3.5 Nouveau dossier : `create_dir`, `unique_name`

`std::fs::create_dir` échoue si le nom existe déjà : la création est atomique, rien à
vérifier avant. `unique_name` trouve « Nouveau dossier », sinon « Nouveau dossier (2) »,
« (3) »… L'interface crée le dossier puis passe aussitôt en renommage, comme l'Explorateur.

### 3.6 La Corbeille : `recycle`

C'est la seule opération qui fait disparaître un fichier ; elle a donc trois garde-fous.

**1. Tout est vérifié avant d'agir.** Si un seul élément est refusé, **rien** n'est fait,
même pour les autres. Sont refusés :

| Cas | Pourquoi |
|---|---|
| chemin relatif | `SHFileOperationW` le résoudrait par rapport au dossier courant du processus |
| chemin verbatim `\\?\…` | non géré par cette API |
| `*` ou `?` dans le chemin | l'API les **développe** : `C:\cours\*` viserait tout le dossier. Un vrai nom ne peut pas en contenir. |
| racine de lecteur | on ne met pas `C:\` à la Corbeille |
| 260 caractères ou plus | `SHFileOperationW` ne gère pas les chemins longs |
| lecteur réseau, clé USB, CD | souvent **sans Corbeille** : Windows supprimerait pour de bon |

**2. `FOF_WANTNUKEWARNING`.** Les drapeaux sont `FOF_ALLOWUNDO` (Corbeille),
`FOF_NOCONFIRMATION` (l'interface a déjà demandé), `FOF_SILENT` et `FOF_NOERRORUI` (pas de
fenêtres de Windows). Mais avec `FOF_NOCONFIRMATION` seul, un élément que la Corbeille ne
peut pas prendre (trop gros, Corbeille désactivée sur ce disque) serait **supprimé
définitivement sans un mot**. `FOF_WANTNUKEWARNING` fait **demander** Windows dans ce cas
précis, malgré `FOF_NOCONFIRMATION`. Si l'utilisateur refuse, l'opération est marquée
interrompue (`fAnyOperationsAborted`) et l'interface dit « rien n'a été supprimé ».

**3. La confirmation dans l'interface**, avant tout appel : la liste des éléments, la
mention « dossier et son contenu », et le rappel que tout se restaure.

**Vérifié pour de vrai** : le test `corbeille_vraie` (lancé à la main, il est `#[ignore]`
pour ne pas remplir la Corbeille à chaque `cargo test`) a envoyé deux fichiers, et la
Corbeille de Windows les liste bien (lu par `Shell.Application`, dossier 10) : ils n'ont
pas été supprimés définitivement.

### 3.7 Lecteurs et dossiers connus

- **Lecteurs** : `GetLogicalDrives` donne les lettres présentes, `GetDriveTypeW` le genre
  (fixe, amovible, réseau, CD, disque en mémoire). Essayer `A:` à `Z:` avec `exists()`
  bloquerait plusieurs secondes sur un lecteur réseau déconnecté ; `GetDriveTypeW` ne lit
  pas le disque. La place libre (`GetDiskFreeSpaceExW`) et le nom du volume
  (`GetVolumeInformationW`) ne sont demandés qu'aux lecteurs locaux, et
  `SetThreadErrorMode` empêche la boîte « Il n'y a pas de disque dans le lecteur » pour un
  lecteur de cartes vide.
- **Dossiers connus** : Bureau, Documents, Téléchargements, Images, Musique, Vidéos et le
  dossier personnel viennent de `SHGetKnownFolderPath`, pas de `%USERPROFILE%\Desktop` :
  OneDrive redirige souvent le Bureau et les Documents ailleurs, et seul le système sait
  où. Les GUID sont recopiés de la documentation Microsoft ; le test
  `lecteurs_et_dossiers_connus` vérifie que le dossier personnel rendu par le système est
  bien `%USERPROFILE%` (un GUID faux rendrait une erreur ou un autre dossier).

---

## 4. Ce que l'index sait d'un dossier : `Coverage`

Chaque fichier de l'explorateur porte un petit point :

| État | Point | Sens |
|---|---|---|
| `Indexed` | plein, ambre | dans l'index : cherchable |
| `Pending` | anneau ambre | lisible, pas encore indexé (indexation en cours, fichier tout neuf) |
| `Failed(raison)` | plein, rouge | lecture tentée, échouée (la raison est dans l'aperçu et l'info-bulle) |
| `Unsupported` | aucun | format non lu, ou image sans OCR |
| `Excluded` | aucun | dans un dossier exclu (`node_modules`, motif des réglages), ou lien |
| `Outside` | aucun | hors du dossier indexé |
| `Inside` | aucun | un dossier à l'intérieur du dossier indexé |

**Coût.** `Coverage::new` fait **un passage** sur les documents de l'index (65 528 pour la
doc Rust) et garde, dans une table, les noms des documents dont le dossier parent est
exactement le dossier affiché ; idem pour les échecs notés dans le `MANIFEST`. Ensuite, chaque
entrée coûte une recherche dans la table. La comparaison des parents est **exacte**, donc
rapide : il faut que le dossier affiché ait la casse du disque, comme les chemins de
l'index. L'application la retrouve (`disk_path`) **seulement dans le dossier indexé** :
retrouver la casse relit chaque dossier du chemin, inutile ailleurs.

Les exclusions sont celles de l'indexation (par défaut plus réglages), appliquées à chaque
nom entre le dossier indexé et le fichier : un fichier de `Cours\node_modules\x\a.txt` est
exclu même si `x` ne l'est pas.

---

## 5. Chercher dans le dossier affiché

### 5.1 Par le contenu : `search_top_in`

La recherche de l'explorateur porte sur le dossier affiché et ses sous-dossiers. Le filtre
s'applique **après l'évaluation booléenne et avant le classement** :

```
requête ─► parse ─► plan ─► boolean::evaluate ─► docs ─► retain(in_scope) ─► scores BM25 ─► best(50)
                                                          ▲ ici
```

Filtrer les 50 meilleurs résultats de tout l'index serait faux deux fois : le `total`
serait celui de l'index, et un dossier dont aucun document n'est dans les 50 meilleurs
globaux n'aurait aucun résultat. `search_top` est devenu `search_top_in(…, None)` : la
recherche de la fenêtre principale ne change pas.

`in_scope(chemin, dossier)` est appelé pour chaque document trouvé, donc **sans
allocation** : comparaison des octets (à la casse ASCII près, pour la lettre du lecteur),
puis exigence d'une **frontière de nom**, sans quoi `C:\Cours` contiendrait
`C:\Cours2\a.txt`. Un séparateur final (`C:\Cours\`) est ignoré, sauf pour une racine
(`C:\`, `/`).

Si le dossier affiché n'est pas indexé, la recherche porte sur **tout l'index**, et
l'interface le dit (« dans tout l'index (ce dossier n'est pas indexé) »).

### 5.2 Par le nom : `names::by_name`

`td3` doit trouver `TD3_correction.pdf`, même si le mot n'apparaît pas dans le contenu.
Pas d'index de plus : on parcourt les chemins des documents, déjà en mémoire. Les mots de
la requête et chaque nom sont mis en minuscules sans accents ; un nom correspond s'il
contient **tous** les mots. La syntaxe de la recherche plein texte est ignorée
(guillemets, `~`, `OR`, mots exclus). Ordre : les noms qui **commencent** par le premier
mot, puis les plus courts (les plus proches de ce qui est tapé), puis par chemin.

**Mesure, puis optimisation.** La première version pliait chaque nom dans une nouvelle
chaîne : 16 à 19 ms par recherche sur 65 528 documents. Un tampon réutilisé et un chemin
rapide pour les noms ASCII (minuscules octet par octet, aucun accent à retirer) donnent
**8 à 9 ms**. L'interface attend une pause de 120 ms dans la frappe avant de chercher.

### 5.3 Deux fenêtres, deux recherches

Les identifiants de documents d'une recherche ne valent que dans **son** instantané ; le
moteur gardait la dernière recherche pour servir ses extraits. Avec deux fenêtres, une
recherche dans l'explorateur aurait rendu périmés les extraits de la fenêtre de recherche.
Le moteur garde donc **une dernière recherche par fenêtre** (`Slot::Search`,
`Slot::Explorer`), testé par `lister_chercher_dans_le_dossier`.

---

## 6. Surveiller le dossier affiché

Le watcher du jalon 5 surveille le dossier indexé **et ses sous-dossiers**. Pour
l'explorateur, c'est l'inverse qu'il faut : surveiller `C:\` en entier signalerait chaque
écriture du système. `Watcher::shallow(dir)` passe `bWatchSubtree = FALSE` à
`ReadDirectoryChangesW` : seuls les changements **dans** le dossier sont signalés (le
test `surveillance_d_un_seul_dossier` vérifie qu'un fichier d'un sous-dossier ne l'est
pas).

`FolderWatch` (application) surveille **un dossier à la fois** : en changer arrête
l'ancienne surveillance (un drapeau, vu par le thread en 100 ms au plus). Les changements
sont **regroupés** : on attend 150 ms de calme, ou au plus 1 s pendant une longue rafale,
avant d'envoyer `dir-changed` à l'interface, qui relit le dossier en gardant la sélection
et le curseur (sauf pendant un renommage, pour ne pas fermer la zone de saisie).

**Limite.** Windows ne note les changements qu'à partir du premier appel à
`ReadDirectoryChangesW`, fait par le thread juste après son démarrage. La surveillance est
demandée **avant** la lecture du dossier, ce qui réduit la fenêtre où un changement
passerait inaperçu, sans l'annuler (F5 reste là).

---

## 7. L'application (`crates/app/src/explorer.rs`)

Sans Tauri, comme `engine.rs` : tout est testé par `cargo test`. Ce module met en forme
pour l'interface ce que le cœur rend.

| Commande | Rôle |
|---|---|
| `explorer_list(path, options)` | surveille puis lit le dossier ; un fichier donne son dossier, fichier sélectionné |
| `explorer_places()` | dossier indexé, dossiers connus, lecteurs |
| `explorer_search(seq, query, dir)` | contenu et noms, limités au dossier s'il est indexé |
| `explorer_snippets(seq, docs)` | extraits de la dernière recherche de l'explorateur |
| `explorer_preview(seq, path)` | aperçu de l'élément sous le curseur |
| `explorer_rename(path, name)` | renommer (espaces autour du nom retirés) |
| `explorer_new_folder(dir)` | « Nouveau dossier » libre |
| `explorer_recycle(paths)` | Corbeille, après confirmation dans l'interface |
| `open_path(path, reveal)` | ouvrir comme un double-clic, ou montrer dans l'Explorateur Windows |
| `open_explorer(path)` | depuis la fenêtre de recherche (Ctrl+E) |
| `explorer_target()` | ce qu'il faut ouvrir au démarrage de la fenêtre (lu une fois) : `{ kind: "path", path }`, ou `{ kind: "home" }` depuis le 2026-12-02 (`--explorer --home`) |

**Chemins tapés** (`parse_location`) : guillemets retirés (« Copier en tant que chemin »
de l'Explorateur les ajoute), `%USERPROFILE%` et les autres variables développés, `C:`
seul devient `C:\` (sinon Windows le comprend comme « le dossier courant du lecteur C »),
`..` résolu. Un chemin relatif est refusé avec un exemple.

**Aperçu** (`preview`) :

- dossier : nombre d'éléments (au plus 10 000 comptés) ;
- image PNG, JPEG, GIF, WebP, BMP de 8 Mo au plus : envoyée en `data:image/…;base64,…`,
  le seul moyen que la CSP laisse (`img-src 'self' data:`) sans ouvrir à la page le
  protocole `asset:` (qui lui donnerait accès aux fichiers). L'encodeur base64 tient en
  quinze lignes, testé sur les vecteurs de la RFC 4648. Pas de SVG : c'est du XML qui peut
  charger d'autres ressources ;
- document lisible par le moteur (texte, PDF, DOCX, PPTX) de 30 Mo au plus : les 4 000
  premiers caractères extraits, et le nombre de pages, diapositives ou lignes. **Jamais
  d'OCR** : seul son cache est relu, si l'index a l'OCR ;
- le reste : une phrase (« pas d'aperçu pour ce type de fichier »).

L'interface n'extrait qu'une fois le curseur arrêté (120 ms), et ignore une réponse
arrivée après une demande plus récente (`seq`, comme la recherche).

---

## 8. La deuxième fenêtre (`main.rs`)

- **Créée à la demande** (`WebviewWindowBuilder`) : par l'entrée « Explorateur » de la
  zone de notification, par Ctrl+E dans la fenêtre de recherche (sur le fichier
  sélectionné), ou par l'argument `--explorer [chemin]`. Déjà ouverte, elle est montrée et
  reçoit le chemin par l'événement `explore`.
- **Mêmes arguments WebView2** que la fenêtre principale, lus dans la configuration. C'est
  obligatoire deux fois : WebView2 refuse deux jeux d'arguments pour un même dossier de
  données (documentation de Tauri), et ce sont ces arguments qui coupent le réseau
  (`docs/jalon6.md`, section 9).
- **Fermée, elle est détruite**, pas cachée : sa page ne reste pas en mémoire, et la
  surveillance de son dossier s'arrête (`WindowEvent::Destroyed`).
- **Événements de fenêtre** : jusqu'ici, toute fenêtre qui perdait le focus était cachée,
  et toute fermeture empêchée. Ces deux règles ne valent plus que pour la fenêtre
  `main` (l'explorateur se cacherait au premier clic sur une autre application).
- **Capacités** : `capabilities/default.json` liste maintenant `main` et `explorer` ; les
  seules permissions restent l'écoute des événements.
- **Une seule page** pour les deux fenêtres : `main.ts` lit l'étiquette de la fenêtre
  (sans appel au Rust) et monte `App` ou `ExplorerApp`.
- **Vérifié** sans rien afficher : `indexfiles-app --hidden --explorer <dossier>` crée la
  fenêtre invisible ; le journal (`INDEXFILES_TRACE=1`) montre la création, puis les
  appels de la page (`status`, `explorer_list … : 5 entrée(s)`), ce qui prouve aussi que
  l'écoute des événements lui est permise (sinon la page s'arrêtait avant le listing).
- **Jamais dans un gestionnaire d'événement.** La documentation de Tauri prévient : sous
  Windows, créer une fenêtre dans un gestionnaire d'événement (ou une commande
  synchrone) **bloque** l'application. Le menu de la zone de notification et l'appel
  d'une deuxième instance passent donc par `spawn_explorer`, qui crée la fenêtre dans un
  thread à part ; `open_explorer` est une commande asynchrone. Vérifié pour la deuxième
  instance : une instance A lancée avec `--hidden`, puis une instance B avec
  `--hidden --explorer <dossier>` ; B s'arrête aussitôt, et le journal de A montre
  « explorateur créé » puis le listing. Le menu de la zone de notification utilise le
  même chemin, mais n'a pas pu être cliqué.

---

## 9. L'interface (`ui/src/explorer/`)

| Fichier | Rôle |
|---|---|
| `ExplorerApp.vue` | l'état : dossier, historique, sélection, clavier, recherche, aperçu, menu, confirmation |
| `FileList.vue` | la liste, virtuelle ; renommage dans la ligne |
| `Sidebar.vue` | dossier indexé, dossiers connus, lecteurs (avec la place occupée) |
| `PreviewPane.vue` | informations et aperçu |
| `SearchResults.vue` | résultats par le nom, puis par le contenu, avec extraits surlignés |
| `format.ts` | tailles (unités de 1 024, comme Windows), dates (« aujourd'hui 14:05 »), types |

**Liste virtuelle.** Seules les lignes visibles, plus huit de marge de chaque côté,
existent dans la page : 30 px par ligne, position calculée depuis le défilement. 33 000
entrées font une page de 50 lignes, pas de 33 000. Au-delà de 50 000 entrées, le reste
n'est pas envoyé (et la barre d'état le dit) : la sérialisation a un coût.

**Clavier** (rien n'exige la souris) :

| Touche | Action |
|---|---|
| ↑ ↓, Page↑ Page↓, Début, Fin | déplacer le curseur ; avec Maj, étendre la sélection |
| clic, Ctrl+clic, Maj+clic | sélectionner, ajouter, étendre |
| Entrée | ouvrir (dossier : y entrer ; fichier : application par défaut) |
| Ctrl+Entrée | montrer dans l'Explorateur Windows |
| Retour arrière, Alt+← / Alt+→ | précédent / suivant |
| Alt+↑ | dossier parent (le dossier quitté reste sélectionné) |
| F2 | renommer (le nom sans l'extension est sélectionné) |
| Suppr | Corbeille, après confirmation |
| Ctrl+Maj+N | nouveau dossier, aussitôt en renommage |
| Ctrl+Maj+C | copier le chemin (plusieurs : un par ligne) |
| Ctrl+L, Alt+D | taper une adresse |
| Ctrl+F, F3 | rechercher dans le dossier ; Ctrl+Entrée sur un résultat : aller à son dossier |
| Ctrl+H | fichiers cachés et système |
| Alt+P | volet d'aperçu |
| F5 | relire |
| lettres | saisie au vol : aller au premier nom qui commence par ce qui est tapé |

**Menu contextuel** : celui de WebView2 (Inspecter, Recharger…) n'a rien à faire ici ; il
est remplacé par un menu à six entrées qui rappelle les raccourcis.

**Préférences** (tri, fichiers cachés, aperçu) : gardées dans le `localStorage` de la
page, par simple confort ; s'il est indisponible, on repart des valeurs par défaut.

**Fenêtre de recherche** : un seul ajout, Ctrl+E, rappelé dans sa barre d'état.

---

## 10. Sécurité : ce qui change

- **Ouvrir n'importe quel fichier.** La fenêtre de recherche n'ouvrait que des documents
  de l'index (`open_file` vérifie `is_indexed`) : la page ne pouvait pas faire lancer un
  chemin quelconque. Un explorateur, par définition, ouvre ce qu'il montre : la nouvelle
  commande `open_path` ouvre tout chemin existant, comme un double-clic dans
  l'Explorateur (un `.exe` se lance). `open_file` garde sa vérification. Ce qui protège la
  page reste en place : CSP stricte (`script-src 'self'`), aucun HTML injecté (Vue
  échappe tout texte, aucun `v-html`), aucune ressource distante.
- **Écrire sur le disque.** Trois opérations, toutes refusées plutôt que risquées :
  renommer n'écrase jamais, créer échoue si le nom existe, la Corbeille ne supprime jamais
  définitivement (section 3.6). Pas de copie, pas de déplacement entre dossiers.
- **Réseau** : rien de nouveau. Aucune dépendance ajoutée, aucun plugin, pas de protocole
  `asset:` ; la deuxième fenêtre a exactement les arguments réseau de la première.

---

## 11. Code `unsafe` ajouté

Toujours dans `core/src/watch/win32.rs` seul (devenu `pub(crate)` pour que `browse` s'en
serve), chaque bloc avec son commentaire `SAFETY` :

| Fonction | DLL | Ce qui la rend sûre |
|---|---|---|
| `GetLogicalDrives` | kernel32 | aucun argument |
| `GetDriveTypeW` | kernel32 | chaîne terminée par un zéro, vivante pendant l'appel |
| `GetDiskFreeSpaceExW` | kernel32 | sorties sur la pile ; troisième compteur nul (permis) |
| `GetVolumeInformationW` | kernel32 | tampon de 261 caractères (maximum documenté), sa longueur exacte passée |
| `SetThreadErrorMode` | kernel32 | rétabli à la fin par `Drop` (`QuietErrors`) |
| `SHGetKnownFolderPath` | shell32 | chaîne rendue lue jusqu'au zéro, puis **toujours** libérée |
| `CoTaskMemFree` | ole32 | libère ce que la précédente a alloué (nul accepté) |
| `SHFileOperationW` | shell32 | structure conforme, liste terminée par **deux** zéros, appel synchrone |

`SHFILEOPSTRUCTW` est déclarée champ pour champ. En 64 bits, l'alignement naturel de
`repr(C)` donne la disposition de `shellapi.h` (56 octets), et une assertion **à la
compilation** le vérifie ; en 32 bits, la structure de Windows est compactée
(`pack(1)`) : la compilation échoue exprès plutôt que d'appeler l'API avec une mauvaise
disposition. La valeur de retour de `SHFileOperationW` est son propre code d'erreur (pas
celui de `GetLastError`), et `fAnyOperationsAborted` est lu après l'appel.

---

## 12. Mesures

Portable de développement, binaire `release`, médiane de 5 à 15 passages
(`indexfiles-bench browse`, section 15). Le dossier est d'abord lu une fois (« 1re
lecture ») : la première lecture d'un gros dossier passe par le disque et l'antivirus.

| Dossier | Entrées | 1re lecture | Lecture | Tri par nom | Tri par date |
|---|---:|---:|---:|---:|---:|
| `C:\Windows\System32` | 4 727 | 4,9 ms | 4,8 à 5,9 ms | 2,2 ms | 2,3 à 2,8 ms |
| `C:\Windows\WinSxS` | 32 898 | 849 ms | 82 à 91 ms | 45 à 49 ms | 40 ms |
| un dossier de cours (10 entrées) | 10 | 0,4 à 3 ms | 65 µs | 2 µs | 2 µs |

| Recherche par nom, doc Rust (65 528 documents) | Trouvés | Avant | Après |
|---|---:|---:|---:|
| `iter` | 239 | 16,2 ms | 8,2 à 9,3 ms |
| `struct vec` | 91 | 19,0 ms | 8,8 ms |
| `cours` | 0 | 17,2 ms | 9,0 ms |

Un dossier ordinaire s'affiche donc en moins d'une milliseconde de travail disque, et le
pire dossier de Windows en un peu plus d'un dixième de seconde à chaud. Le tri par nom de
WinSxS (45 ms) n'a pas été profilé plus finement ; il n'est refait qu'à la lecture du
dossier (navigation, changement de tri, F5).

---

## 13. Ce qui n'est pas vérifié, et les limites

- **Rien de visuel n'a été vu** : l'écran était le tien, en cours d'utilisation (pas de
  capture, pas de frappe simulée). La fenêtre a été créée invisible et ses appels lus dans
  le journal ; la mise en page, le défilement de la liste virtuelle, le menu contextuel,
  la boîte de confirmation et le renommage dans la ligne sont **à essayer**.
- **Copier le chemin** passe par `navigator.clipboard.writeText`, permis dans une page
  servie en contexte sûr (`tauri://`) : non essayé dans WebView2.
- **La boîte « supprimer définitivement ? »** de Windows (`FOF_WANTNUKEWARNING`) n'a pas
  pu être provoquée : elle demande un fichier plus gros que la Corbeille, ou une
  Corbeille désactivée. Elle n'a pas de fenêtre parente et pourrait s'ouvrir derrière
  l'explorateur.
- **Course du renommage** (section 3.4) : un fichier créé par un autre programme entre la
  vérification et le renommage serait écrasé. **Corrigé au jalon 11** (`MoveFileExW` sans
  `MOVEFILE_REPLACE_EXISTING`).
- **Fenêtre de démarrage de la surveillance** (section 6).
- **Corbeille désactivée ou élément trop gros sur un disque fixe** : la seule protection
  est alors `FOF_WANTNUKEWARNING`, dont le comportement vient de la documentation de
  Microsoft et n'a pas été observé (ci-dessus). C'est la seule garantie de « jamais de
  suppression définitive » qui ne repose pas sur un test.
- **Pas de Corbeille** sur les clés USB et les lecteurs réseau, ni pour les chemins de
  260 caractères ou plus : refusé, avec la raison. L'Explorateur Windows le fait (en
  supprimant définitivement après confirmation).
- **Taille de la fenêtre** non retenue d'une ouverture à l'autre.
- **Icônes** : des pastilles par extension, pas les icônes de Windows (il faudrait
  `SHGetFileInfo` et convertir des `HICON` en images).
- **Dossiers de plus de 50 000 entrées** : tronqués (aucun sur ce portable ; WinSxS en a
  33 000).

---

## 14. Tests ajoutés (249 au total, tous verts ; un de plus lancé à la main)

| Test | Vérifie |
|---|---|
| `browse::tri_naturel` | nombres par valeur, casse et accents ignorés, très grands nombres, `7` avant `007` |
| `browse::tri_par_colonne_dossiers_d_abord` | dossiers d'abord dans les deux sens, chaque colonne |
| `browse::noms_refuses` | 19 noms refusés (réservés avec extension, point final…) et 7 acceptés |
| `browse::lister_un_dossier` | genre, taille, date, extension, `entry` identique au listing |
| `browse::fichier_cache` | attribut caché lu |
| `browse::renommer_sans_jamais_ecraser` | refus d'écraser (cible intacte), casse seule, dossier |
| `browse::nouveau_dossier_et_nom_libre` | `(2)`, `(3)`, nom réservé refusé |
| `browse::corbeille_refuse_avant_d_agir` | six refus, et le fichier valide n'est jamais touché |
| `browse::corbeille_vraie` (`#[ignore]`) | deux fichiers dans la vraie Corbeille |
| `browse::fil_d_ariane` | `C:\`, racine seule, UNC |
| `browse::lecteurs_et_dossiers_connus` | lecteur système fixe avec sa place ; GUID du profil juste |
| `query::dans_un_dossier` | total du dossier, frontière de nom, casse ASCII, racine |
| `names::mots_de_la_requete`, `names::par_nom_dans_un_dossier` | syntaxe ignorée, ordre, accents |
| `tests/browse.rs::etat_de_chaque_entree` | les sept états sur un vrai index, recherche limitée |
| `tests/browse.rs::surveillance_d_un_seul_dossier` | un sous-dossier n'est pas signalé |
| `explorer::base64_rfc4648` | vecteurs de la RFC |
| `explorer::chemins_tapes` | guillemets, `C:`, `..`, variables d'environnement |
| `explorer::lister_chercher_dans_le_dossier` | casse retrouvée, états, tri, recherche par dossier et par nom, une recherche par fenêtre |
| `explorer::apercus` | texte, dossier, image en `data:`, fichier absent |
| `explorer::operations_et_surveillance` | nouveau dossier, renommage, refus d'écraser, `dir-changed` reçu |

---

## 15. Comment tester

```powershell
cargo test --workspace
# La vraie Corbeille (dépose deux petits fichiers de test dans la tienne) :
cargo test -p indexfiles-core corbeille_vraie -- --ignored

# L'explorateur, sur une copie de réglages, sans toucher à l'index réel :
cd ui; npm run build; cd ..
$env:INDEXFILES_DATA_DIR = "$env:TEMP\indexfiles-essai"
cargo run -p indexfiles-app -- --explorer D:\Code\IndexFiles\tests\fixtures\corpus
# ou : lancer l'application, puis « Explorateur » dans la zone de notification,
# ou Ctrl+E dans la fenêtre de recherche.

# Mesures (section 12) :
cargo build --release -p indexfiles-bench
target\release\indexfiles-bench browse C:\Windows\System32 C:\Windows\WinSxS --runs 10 `
    --index-dir target\bench\idx-rust --name iter
```

À essayer en priorité : naviguer au clavier seul, F2 puis Échap, Suppr puis Annuler,
taper `td` dans un dossier de cours, Ctrl+F dans le dossier indexé puis dans `C:\`
(« dans tout l'index »), créer un fichier depuis un autre programme pendant que le
dossier est affiché (il doit apparaître seul).

---

## 16. Suite possible (jalon 11, sur demande)

1. **Copier, couper, coller, déplacer** (glisser-déposer compris) : conflits de noms,
   progression, annulation ; `IFileOperation` ou du code à nous.
2. **Ouvrir à la bonne page** depuis un résultat (selon les lecteurs PDF que tu utilises).
3. **Filtres de recherche** : par type (`type:pdf`), par date (`modifié:2025`), par dossier
   tapé dans la requête.
4. **Onglets** et volet de dossiers en arbre.
5. **Icônes et miniatures** de Windows (`SHGetFileInfo`, `IThumbnailCache`).
6. **Plusieurs dossiers indexés** (changement du `MANIFEST`, noté depuis le jalon 6).
