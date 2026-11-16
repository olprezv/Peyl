# Jalon 5 : ce qui se passe, expliqué

Le jalon 5 fait d'IndexFiles un index **vivant** :

1. **indexation incrémentale** : `indexfiles index` ne relit que les fichiers ajoutés ou
   modifiés depuis la dernière fois, et retire ceux qui ont disparu ;
2. **surveillance** : `indexfiles watch` garde l'index à jour au fil de l'eau, quelques
   secondes après chaque changement ;
3. **plusieurs segments**, des **marques de suppression** et une **fusion en tâche de
   fond** ;
4. **résistance aux crashs** : un arrêt brutal, à n'importe quel moment, laisse un index
   complet et cohérent ;
5. **recherche concurrente** : on cherche pendant qu'on écrit, sans verrou, dans le
   même processus comme depuis un autre.

Tes deux choix :
- **ReadDirectoryChangesW appelée par une FFI écrite à la main** : aucune dépendance de
  plus. C'est le seul code `unsafe` du projet, confiné dans `watch/win32.rs` ; la crate
  est compilée avec `#![deny(unsafe_code)]`, qui l'interdit partout ailleurs.
- **L'OCR reste désactivé par défaut** (`--ocr` pour l'activer). Question réglée.

Le format des segments **ne change pas** (version 2). Le `MANIFEST` passe en
**version 2** ; la version 1 reste lue.

---

## 1. En bref

Sortie réelle, sur une copie du corpus de test (chemins raccourcis) :

```powershell
PS> indexfiles index …\corpus                 # 1re fois : tout est lu
documents           : 8
changements         : 8 ajouté(s), 0 modifié(s), 0 supprimé(s), 0 inchangé(s)
indexation          : 32ms
segments            : 1 (2.2 Ko, génération 1)

PS> indexfiles index …\corpus                 # sans changement : rien n'est relu
changements         : 0 ajouté(s), 0 modifié(s), 0 supprimé(s), 8 inchangé(s)
indexation          : 716µs
segments            : 1 (2.2 Ko, génération 1)

PS> indexfiles watch …\corpus                 # puis on travaille normalement
[00:00:00] surveillance de « …\corpus » (Ctrl+C pour arrêter)
[00:00:00] index à jour : +0 ajouté(s), ~0 modifié(s), -0 supprimé(s) ; 8 inchangé(s) ; 8 document(s), 1 segment(s), génération 1
[00:00:04] code, code2, notes\q.txt : +2 ajouté(s), ~0 modifié(s), -1 supprimé(s) ; 9 document(s), 2 segment(s), génération 2

PS> indexfiles search zebulon                 # pendant le watch, dans un autre terminal
notes\q.txt  (ligne 1)
1 résultat(s) — index de 9 document(s) chargé en 332µs, recherche en 60µs

PS> indexfiles index …\corpus                 # pendant le watch
erreur : un autre indexeur écrit déjà dans « …\idx » (un « indexfiles watch » est-il lancé ?)
```

Ici, pendant le `watch`, on a créé `notes\q.txt` (« Zébulon découvre la convolution ») et
renommé le dossier `code` en `code2`, coup sur coup. Le lot donne **une seule validation**
(génération 2) et **un seul segment** de plus (section 8.3) : le renommage est une
suppression (`code`) et un ajout (`code2`) dans le même segment que `q.txt`. Pas de
fusion : il faut 4 segments du même niveau, ou 20 % de documents supprimés dans un
segment, et le premier n'en a qu'un sur 8 (section 7.2). Sortie du binaire release
du 12/11, `--index-dir` temporaire. Les mesures sur un gros dossier sont en section 12.

Pendant qu'un `watch` tourne, `indexfiles search` marche normalement. Un deuxième
`indexfiles index` sur le même dossier d'index est refusé : un seul écrivain à la fois.

---

## 2. Vue d'ensemble

```text
                      ┌──────────── processus « watch » ─────────────┐
 Windows              │                                              │
 ReadDirectoryChangesW ──► thread watcher ──► Debouncer ──► sync ──► Index (écrivain)
 (watch/win32.rs)     │    (watch/mod.rs)     regroupe,     (sync.rs)  │  stage : segment
                      │                       attend le                │  commit : MANIFEST
                      │                       calme                    ▼
                      │                                   Arc<DiskIndex> (instantané)
                      │                                     ▲        │
                      │        thread de fusion ────────────┘        │ clone de l'Arc
                      │        (maybe_merge, sans verrou)            ▼
                      │                                 recherches (sans verrou)
                      └──────────────────────────────────────────────┘
 autre processus : indexfiles search ──► DiskIndex::open (relit MANIFEST + segments)
```

| Module | Rôle |
|---|---|
| `store/manifest.rs` | le `MANIFEST` v2 : segments, suppressions, options, échecs |
| `store/reader.rs` | `DiskIndex` : lecture de plusieurs segments comme un seul index |
| `store/writer.rs` | `Index` : l'écrivain (verrou, validation, instantanés, fusions) |
| `store/merge.rs` | fusion de segments et politique de fusion |
| `sync.rs` | réconciliation : comparer le disque à l'index, appliquer la différence |
| `watch/mod.rs` | watcher, regroupement des rafales, boucle de surveillance |
| `watch/win32.rs` | les 5 fonctions de `kernel32.dll` (seul code `unsafe`) |

**Idée directrice : le disque est la référence.** Le watcher ne sert qu'à dire *où*
regarder. La décision (ajouter, relire, retirer) est toujours prise en comparant le
disque à l'index, par le même code qu'au démarrage. Un événement perdu, un débordement,
un crash : la réconciliation suivante rattrape tout.

---

## 3. Le `MANIFEST` version 2 (`store/manifest.rs`)

> **Jalon 18 : version 3.** Deux changements seulement : à la place de la racine, un
> `varint` nombre de racines suivi de leurs chemins (les dossiers indexés, dans l'ordre
> des réglages, jamais l'un dans l'autre) ; et des chemins d'échecs **absolus** (un
> échec peut appartenir à n'importe quelle racine). La version 2 ci-dessous est encore
> lue : une liste d'une racine, échecs rendus absolus ; le manifeste suivant est écrit en
> version 3. Un programme du jalon 17 refuse un manifeste version 3 sans y toucher
> (« manifeste en version 3 »). Détails : [`jalon18.md`](jalon18.md).

> **Jalon 19 : version 4.** Un `varint` de plus après l'octet des options : la version du
> code d'extraction (`extract::VERSION`, 1 au jalon 19). Si elle diffère de celle du
> programme, l'écrivain reconstruit tout (`Rebuild::ExtractionChanged`), comme quand
> l'option OCR change. La version 3 est encore lue, avec une extraction 0 (donc
> reconstruite). Détails : [`jalon19.md`](jalon19.md), section 1.

```text
"IXFMAN\r\n" · version u32 = 2 · génération u64
racine indexée (chemin, même codage que dans les segments)
u8 options : bit 0 = OCR activé
varint nombre de segments
  pour chaque segment : varint longueur + nom
                        varint nombre de documents supprimés
                        leurs numéros locaux (1er, puis écarts)
varint nombre de fichiers illisibles
  pour chacun : chemin relatif à la racine · varint taille · varint date
                varint longueur + raison (UTF-8)
CRC-32 u32 de tout ce qui précède
```

Exemple réel : le corpus de test indexé, puis `notes\algorithmes.md` modifié et
réindexé (305 octets) :

```text
49 58 46 4D 41 4E 0D 0A        "IXFMAN\r\n"
02 00 00 00                    version 2
02 00 00 00 00 00 00 00        génération 2
00 6D 43 3A 5C 55 73 …         racine : UTF-8 (00), 109 octets, "C:\Users\…\m\c"
00                             options : OCR désactivé
02                             2 segments
  10 "seg_00000001.ixf"          nom de 16 octets
  01 03                          1 supprimé : le document local 3 (l'ancien algorithmes.md)
  10 "seg_00000002.ixf"          nom de 16 octets
  00                             aucun supprimé (la nouvelle version y est)
02                             2 fichiers illisibles
  00 12 "divers\binaire.txt"     chemin relatif, 18 octets
  10 A4 9F F8 … 18               taille 16 · date (varint, ns depuis 1970)
  0F "contenu binaire"           raison, 15 octets
  00 13 "divers\corrompu.pdf" 1D A4 9F … 34 "PDF illisible : failed parsing cross reference table"
87 27 20 22                    CRC-32
```

**Pourquoi les suppressions sont dans le manifeste**, et pas dans des fichiers `.del` à
part comme chez Lucene : un fichier modifié donne *à la fois* un nouveau segment (sa
nouvelle version) et une suppression (l'ancienne). Les deux doivent devenir visibles
**ensemble**, sinon une recherche verrait deux versions, ou aucune. Avec un seul
fichier remplacé d'un coup, c'est automatique. Le manifeste reste petit : la fusion
efface les suppressions (section 7).

**Pourquoi les fichiers illisibles y sont notés**, avec leur taille et leur date : sans
cela, un PDF abîmé serait relu (et échouerait) à chaque passe. Il n'est réessayé que
s'il change.

**L'option OCR y est notée** : un index construit sans OCR ne contient pas le texte des
images. Si on relance avec `--ocr` (ou sans), l'index est **reconstruit en entier**
(section 6.5), sinon les images déjà vues ne seraient jamais lues.

**Version 1** (jalons 2 à 4) : encore lue, comme un index d'un seul segment sans
suppression. Un index du jalon 4 se met donc à jour sans rien refaire. (L'index réel de
l'auteur était encore au format de segment 1, du jalon 3 : il est maintenant
**reconstruit tout seul** au premier `index`, avec un message, au lieu d'une erreur.)

---

## 4. Lire plusieurs segments comme un seul index (`store/reader.rs`)

Les requêtes (`query/`) ne connaissent que le trait `IndexRead`, avec des identifiants
de documents `0..doc_count()`. Le lecteur multi-segments présente donc les segments
**bout à bout, sans les documents supprimés** :

```text
segment A : locaux 0 1 2 3   supprimé : 1      → globaux 0 · 1 2
segment B : locaux 0 1 2     supprimé : aucun  → globaux 3 4 5
                                   (base de B = 3 = nombre de vivants de A)
```

Pour chaque segment, deux tables, construites à l'ouverture (O(nombre de documents)) :

| Table | Sens | Exemple pour A |
|---|---|---|
| `live[i]` | global → local : le i-ième vivant | `[0, 2, 3]` |
| `rank[local]` | local → global : rang parmi les vivants, ou `DELETED` | `[0, ✗, 1, 2]` |

Les deux sont **croissantes** : une liste triée de documents reste triée après
conversion, ce dont dépendent les fusions de listes (ET, OU, NON).

**Pourquoi des identifiants denses, sans trou ?** Parce que trois calculs utilisent
« tous les documents » : la négation seule (`-brouillon` = complément), le nombre `N`
de BM25 et la longueur moyenne. Avec des trous, un document supprimé apparaîtrait dans
`-brouillon` et fausserait les scores. Ici, il n'existe tout simplement plus. Le module
`query` n'a pas changé, sauf une signature (ci-dessous).

### Les termes

Un même mot a un ordinal différent dans chaque segment :
`TermId global = base du segment + ordinal local` (comme pour les documents). Pour
`fourier`, présent dans A (ordinal 40) et B (ordinal 12), avec 61 termes dans A :
identifiants 40 et 61 + 12 = 73.

Un mot de requête devient déjà, depuis le jalon 3, un **groupe** de termes (racine
française, anglaise, forme sans accents). Les identifiants de plusieurs segments s'y
ajoutent simplement, et BM25 fait déjà ce qu'il faut : il **additionne les tf** et
prend **l'union des documents** comme df. L'union des documents de `fourier` dans A et
dans B, c'est exactement le df global. Les scores sont identiques **au bit près** à
ceux d'un index reconstruit de zéro (testé, section 13).

Trois précautions :

1. **Résoudre par chaînes, puis chercher partout.** Une clé sans accents (`donnee`)
   donne des termes dans le segment A ; mais le segment B peut contenir le même terme
   `don` sans y avoir rencontré la forme `données`. On rassemble donc d'abord les
   *chaînes* (racines + termes des clés sans accents, tous segments confondus), puis on
   cherche chaque chaîne dans *chaque* segment.
2. **Termes morts.** Un terme dont tous les documents sont supprimés est ignoré.
   Sinon, `fourrier` ne déclencherait plus la recherche approchée (un terme « existe »)
   ou un terme mort à distance 1 écarterait un terme vivant à distance 2. Pour une
   recherche exacte, on ne vérifie que le terme cherché ; pour la recherche approchée,
   qui parcourt tout le vocabulaire, une table « vivant ou non » est calculée une fois
   par segment ayant des suppressions (`OnceLock`), puis réutilisée.
3. **Un terme une seule fois dans la recherche approchée.** `for_each_term` donne
   maintenant `(terme, [identifiants])` au lieu de `(identifiant, terme)` : sinon
   `fourier`, présent dans trois segments, compterait pour trois des 50 suggestions.
   C'est le seul changement de signature dans `query`.

### La fusion à k voies des vocabulaires

`for_each_term` (et la fusion de segments, section 7) parcourent **plusieurs
vocabulaires triés en même temps**. On garde l'entrée courante de chaque table, on prend
la plus petite clé, on avance les tables qui l'avaient :

```text
A : calcul  fourier  signal          clé min  tables
B : fourier  laplace                 calcul   A
                                     fourier  A, B   ← un seul appel, deux identifiants
                                     laplace  B
                                     signal   A
```

Le résultat reste dans l'ordre alphabétique, donc l'automate de Levenshtein garde sa
réutilisation des préfixes. Avec peu de segments (une poignée), chercher le minimum
linéairement suffit. Avec un seul segment, aucune clé n'est copiée.
`strtable::Table` a reçu pour cela un curseur public (`iter`), qu'on peut faire avancer
pour plusieurs tables à la fois, ce que `for_each` ne permettait pas.

---

## 5. L'écrivain : `Index` (`store/writer.rs`)

### 5.1 Ce qu'il garde

```rust
pub struct Index {
    dir: PathBuf,
    _lock: File,                         // LOCK, verrouillé tant que l'Index existe
    state: Mutex<State>,                 // l'état de l'écrivain
    current: RwLock<Arc<DiskIndex>>,     // l'instantané courant
    merging: Mutex<()>,                  // une seule fusion à la fois
    rebuild_reason: Option<Rebuild>,
}
struct State {
    manifest: Manifest,                  // le dernier validé
    parts: Vec<Arc<Part>>,               // ses segments, avec leurs suppressions
    by_path: HashMap<PathBuf, DocLoc>,   // fichier → (segment, numéro local) de sa version vivante
    next_number: u64,                    // prochain numéro libre (segments, générations)
    reserved: HashSet<String>,           // segments écrits, pas encore validés
    rebuild: bool,                       // la prochaine validation remplace tout
    …
}
```

`by_path` permet, quand `notes.md` est modifié, de retrouver en O(1) l'ancienne version à
supprimer.

### 5.2 Le cycle d'une écriture

```text
stage(lot)  : encode le lot en segment → seg_N.ixf.tmp → fsync → seg_N.ixf
              nom réservé : le ménage n'y touche pas ; personne ne le lit encore
commit(...) : 1. suppressions : fichiers disparus, anciennes versions des fichiers relus
              2. segments entièrement supprimés retirés de la liste
              3. MANIFEST.tmp → fsync → renommé sur MANIFEST    ◄── VALIDATION
              4. nouvel instantané Arc<DiskIndex> échangé
              5. ménage : segments et .tmp que personne ne référence ni ne réserve
```

Un `Part` (segment + suppressions + tables `live`/`rank`) est **réutilisé** d'un
instantané au suivant tant que ses suppressions ne changent pas : on ne recalcule que ce
qui a bougé, et sa table de termes vivants reste en cache.

**Numéros.** Segments et générations partagent un compteur : chaque segment écrit prend
le numéro suivant, et la validation prend comme génération le plus grand numéro utilisé
(au moins l'ancienne génération + 1). La génération reste strictement croissante, et
un nom de segment n'est jamais réutilisé, même après un crash (le compteur part du plus
grand numéro trouvé sur le disque, orphelins compris).

### 5.3 Un seul écrivain : le fichier `LOCK`

`Index::open` crée `LOCK` et le verrouille avec `File::try_lock` (bibliothèque standard,
qui appelle `LockFileEx` sous Windows). Si un `watch` tourne déjà, un `index` reçoit :

```text
erreur : un autre indexeur écrit déjà dans « … » (un « indexfiles watch » est-il lancé ?)
```

Le verrou disparaît avec le processus, **même s'il plante** : pas de verrou fantôme à
supprimer à la main. Les lecteurs (`search`) ne le prennent pas.

### 5.4 Crashs

| Moment du plantage | Sur le disque | Au redémarrage |
|---|---|---|
| pendant l'écriture d'un segment | `seg_N.ixf.tmp` à moitié écrit | ignoré, puis supprimé |
| segment renommé, manifeste pas encore | `seg_N.ixf` orphelin | ignoré, puis supprimé |
| pendant `MANIFEST.tmp` | manifeste temporaire à moitié écrit | ignoré : l'ancien `MANIFEST` est intact |
| après le renommage du manifeste | tout est validé | le nouvel index |
| pendant une fusion | segment fusionné orphelin | ignoré ; les segments d'origine sont intacts |

Dans tous les cas : l'index de la **dernière validation**, complet. Le ménage est fait
à l'ouverture de l'écrivain suivant (il tient le verrou : tout ce qui n'est pas
référencé vient d'un écrivain mort). Puis la réconciliation de départ de `watch` (ou
le `index` suivant) rattrape les fichiers changés entre-temps : **rien n'est perdu**,
puisque le disque est la référence.

Une exception volontaire au ménage d'ouverture : si l'index existant **n'a pas pu être
lu** (erreur d'entrée-sortie : disque débranché, antivirus, droits), ses segments ne sont
pas supprimés tout de suite. L'erreur est peut-être passagère, et une reconstruction
interrompue détruirait sinon un index valable. La première validation s'en charge.

L'exception ne s'applique pas à un index **obsolète** : écrit par une version
précédente, ou abîmé (somme de contrôle fausse, segment absent). Ses fichiers ne
serviront plus jamais : ils sont supprimés dès l'ouverture, et la reconstruction se
fait au fil de l'eau (section 6.5). À l'inverse, un index écrit par une version **plus
récente** du programme n'est jamais touché : `Index::open` renvoie l'erreur, au lieu de
détruire le travail d'un programme plus à jour (test `index_plus_recent_jamais_touche`).

| L'index existant… | `Rebuild` | Ménage à l'ouverture | Validation |
|---|---|---|---|
| est valable | aucun | les orphelins | au fil de l'eau |
| n'existe pas | aucun | les orphelins | au fil de l'eau |
| est d'une version précédente, ou abîmé | `Obsolete` | **tous** ses segments | au fil de l'eau |
| n'a pas pu être lu | `Unreadable` | rien | d'un seul coup, à la fin |
| est d'un autre dossier, ou d'une autre option OCR | `OtherRoot`, `OcrChanged` | les orphelins | d'un seul coup, à la fin |
| (demande : `index --full`) | `Requested` | les orphelins | d'un seul coup, à la fin |
| est d'une version plus récente | — | rien | refusé : erreur |

(« Les orphelins » : les fichiers que le manifeste ne cite pas, laissés par un écrivain
interrompu.)

### 5.5 Recherche pendant l'écriture : les instantanés

```rust
pub fn snapshot(&self) -> Arc<DiskIndex> {
    self.current.read().unwrap().clone()       // une incrémentation de compteur
}
```

Une recherche prend l'instantané courant et travaille dessus **aussi longtemps qu'elle
veut, sans verrou**. Un `DiskIndex` ne change jamais : une validation en construit un
autre et remplace le pointeur (le `RwLock` n'est tenu que le temps de copier ou de
remplacer un pointeur). L'ancien instantané est libéré quand la dernière recherche qui
l'utilise se termine. C'est le principe du *read-copy-update*, avec `Arc` comme
compteur de lecteurs, et sans aucune crate.

**Depuis un autre processus**, `indexfiles search` relit le `MANIFEST` puis les segments.
Si un segment disparaît entre les deux (fusion validée entre-temps), il relit le
manifeste, qui désigne alors le nouveau. Il recommence **tant que la génération
avance** : l'écrivain progresse, chaque essai perdu veut seulement dire qu'il a validé
pendant la lecture. Si la génération ne bouge pas d'un essai au suivant, le segment a
vraiment disparu : index abîmé (test `segment_vraiment_absent_signale_abime`). Au-delà de
64 essais tous perdus, l'erreur est `StoreError::Busy` (« réessaie dans un instant ») ;
cette borne ne sert qu'à ne jamais tourner indéfiniment.

La première version s'arrêtait après **3 essais**. Le test
`lecteur_d_un_autre_processus_pendant_les_validations` (un écrivain qui valide 25 fois
et fusionne en 2 s, en debug) échouait alors environ une fois sur huit : en notant les
générations lues, les trois essais perdus portaient chaque fois sur trois générations
**différentes** (`[8, 15, 21]`, `[2, 3, 4]`…). Ce n'était pas un index abîmé, seulement
un lecteur plus lent que l'écrivain. Avec la nouvelle règle : 0 échec sur 80 passages de
la suite. En usage réel, `watch` attend 1,5 s de calme entre deux lots : un essai perdu
est déjà rare. Les segments sont lus en entier puis fermés
(pas de `mmap`, décision du jalon 2) : Windows laisse donc toujours supprimer un segment
fusionné, même pendant une recherche. (Jalon 7 : les fichiers restent ouverts, en
partage avec suppression, ce qui garde cette propriété.)

---

## 6. La réconciliation (`sync.rs`)

C'est le cœur de l'incrémental, partagé par `index`, le démarrage de `watch` et chaque
lot d'événements :

| sur le disque | dans l'index | action |
|---|---|---|
| même taille, même date | indexé | rien : le fichier n'est **pas ouvert** |
| taille ou date différente | indexé | relu : nouvelle version, ancienne supprimée |
| présent | absent | lu : ajouté |
| absent | indexé | retiré de l'index |
| même taille, même date | noté illisible | rien : on ne réessaie pas |

`sync_paths(index, [chemins], options)` fait cela pour une liste de chemins (fichiers,
dossiers, ou chemins qui n'existent plus) en **une seule passe et une seule
validation**. `sync(index, chemin)` en est le cas d'un seul chemin.

### 6.1 Date lue *avant* l'extraction

Si un fichier change pendant qu'on le lit, il faut enregistrer l'*ancienne* date : la
passe suivante verra une date différente et le relira. Dans l'autre sens (date
nouvelle, contenu ancien), la modification serait manquée pour toujours. `build_index`
lisait la date après l'extraction ; c'est corrigé aussi.

### 6.2 Prudence avec les suppressions

Un dossier qu'on n'a **pas pu parcourir** (accès refusé, disque débranché) n'est pas un
dossier vide : ses fichiers indexés sont **gardés**. Si la racine elle-même est
introuvable, la passe échoue avec une erreur, sans rien toucher (testé : on renomme le
dossier indexé, la passe échoue, l'index garde tous ses documents).

### 6.3 Fichiers ouverts par un autre programme

Quand Word enregistre, le fichier est brièvement ouvert **sans partage** : l'ouvrir
échoue avec `ERROR_SHARING_VIOLATION` (32) ou `ERROR_LOCK_VIOLATION` (33). Ce n'est pas
un fichier illisible : on **garde l'ancienne version** dans l'index et on le signale
dans `SyncReport::retry`. `watch` le réessaie 3 s plus tard, jusqu'à 5 fois. `index`
l'affiche (« ouvert par un autre programme, non relu pour l'instant »).

Les fichiers de verrou d'Office (`~$cours.docx`, quelques octets illisibles créés à
l'ouverture d'un document) sont maintenant exclus par défaut, grâce aux motifs par
préfixe (`~$*`), nouveaux eux aussi.

### 6.4 Mémoire bornée

Les documents lus s'accumulent dans un `InMemoryIndex`, qui tient une **estimation** de
sa taille (positions, postings, termes, documents). Au-delà de
`BuildOptions::memory_budget` (64 Mo par défaut), le lot est écrit en segment et
**validé**. Conséquences :

- la mémoire ne dépend plus de la taille du dossier (au jalon 2, 5 000 fichiers
  demandaient tout l'index en RAM avant l'écriture) ;
- une longue première indexation **interrompue reprend où elle en était** : les
  fichiers déjà validés ont leur taille et leur date dans l'index. C'est aussi le cas
  de la reconstruction d'un index obsolète (section 6.5) ;
- les petits segments ainsi produits sont ensuite fusionnés (section 7).

### 6.5 Reconstruction complète

`index --full`, un changement de dossier (`--index-dir` réutilisé pour un autre
dossier), un changement d'option OCR ou un index qui n'a pas pu être lu déclenchent une
**reconstruction** : les segments sont écrits au fil de l'eau (mémoire bornée), mais
validés **tous ensemble, à la fin**, en remplaçant tout. Jusque-là, les recherches
voient l'ancien index, entier (testé : plusieurs segments écrits, une seule validation).

**Un index obsolète** (`Rebuild::Obsolete` : version précédente, ou abîmé) fait
exception. Il n'y a rien à protéger : aucune recherche ne peut le lire. Le garder jusqu'à
la fin n'apporterait rien, et une interruption ferait **tout recommencer** : sur un gros
dossier, dont la première lecture prend des dizaines de minutes (section 12), c'est le
pire cas. L'index obsolète est donc supprimé à l'ouverture, et la reconstruction se
déroule comme une première indexation : validée par lots, elle **reprend où elle en
était** après une interruption. C'est ce qui se passe au premier `indexfiles index` sur
un index des jalons 3 et 4 (segments au format 1) :

```powershell
PS> indexfiles search zebulon                 # avant : l'ancien index est refusé
erreur : index créé par une version précédente (segment au format 1, attendu 2) : relance « indexfiles index <dossier> »

PS> indexfiles index …\corpus
index existant inutilisable (segment au format 1, le format actuel est 2) : il est reconstruit ; une interruption reprendra où elle en était
documents           : 9
changements         : 9 ajouté(s), 0 modifié(s), 0 supprimé(s), 0 inchangé(s)
segments            : 1 (2.2 Ko, génération 2)

PS> indexfiles index …\corpus                 # ensuite : rien n'est relu
changements         : 0 ajouté(s), 0 modifié(s), 0 supprimé(s), 9 inchangé(s)
```

(Index temporaire dont le segment a été ramené au format 1 en changeant son octet de
version ; l'ancien segment a bien disparu du dossier.) Le test
`ancien_format_reconstruit_au_fil_de_l_eau` vérifie la reprise : une première passe
limitée à `notes`, interrompue, puis la suivante classe ces fichiers « inchangés » et le
résultat est identique à une reconstruction.

### 6.6 Casse des noms

Sous Windows, `Notes.txt` et `notes.txt` sont le même fichier, mais l'index compare les
chemins à l'identique. Un renommage qui ne change que la casse, signalé par le watcher
sous l'ancien nom, aurait donné deux documents. Deux règles :

- un chemin à réconcilier est d'abord converti à la **casse réelle du disque**
  (`walk::disk_case`, qui relit les noms dans chaque dossier parent) ;
- la recherche des fichiers déjà indexés sous ce chemin **ignore la casse**
  (`walk::starts_with_fs`).

L'ancien nom n'est alors plus vu, il est retiré ; le nouveau est ajouté. La CLI convertit
de même le dossier indexé : `index c:\cours` et `index C:\Cours` désignent le même index.

---

## 7. La fusion (`store/merge.rs`)

### 7.1 L'algorithme

```text
A : docs 0 1 2 (1 supprimé)      B : docs 0 1
       │   ╳ │                          │ │
       ▼     ▼                          ▼ ▼
fusion : 0   1                          2 3       remap[A] = [0, ✗, 1]
                                                  remap[B] = [2, 3]
```

1. **Documents** : ceux de A, puis ceux de B, sans les supprimés. Les nouveaux numéros
   croissent dans chaque segment et d'un segment au suivant : une liste de postings
   recopiée segment après segment reste triée, sans tri.
2. **Vocabulaire** : fusion à k voies (section 4). Pour chaque terme, les postings de
   chaque segment sont décodés (`TermPostings::for_each_posting`), renumérotés, et
   réencodés. Un terme sans document vivant disparaît.
3. **Clés sans accents** : union, par clé, des termes renumérotés.

Aucun fichier indexé n'est relu : tout vient des postings stockés. Le segment produit
est écrit par le même `SegmentWriter` que l'indexation (l'encodage a été découpé pour
cela : `encode` pour un index en mémoire, `push_term` / `push_unaccented` pour un
flux de termes déjà triés). Depuis le jalon 8, `push_term` est devenu `add_posting` +
`finish_term`, et les postings partent dans le fichier au fil de l'eau (`jalon8.md`,
section 5).

### 7.2 La politique : des niveaux

| niveau | taille vivante du segment |
|---|---|
| 0 | moins de 4 Mo |
| 1 | de 4 à 16 Mo |
| 2 | de 16 à 64 Mo |
| … | ×4 à chaque niveau |

- Dès que **4 segments** ont le même niveau, ceux du niveau le plus bas sont fusionnés
  (au plus 10 à la fois). Le résultat monte d'un niveau. Un document n'est donc
  recopié qu'un nombre **logarithmique** de fois : c'est le *tiered merge* de Lucene,
  en plus simple.
- Sinon, un segment dont **au moins 20 %** des documents sont supprimés est réécrit
  seul, pour récupérer la place.
- La taille « vivante » tient compte des suppressions : 40 Mo dont 90 % supprimés
  comptent comme 4 Mo.

`Index::compact()` fusionne tout en un seul segment (utilisé par les tests ; utile pour
un futur bouton « optimiser »).

### 7.3 Fusion en tâche de fond, pendant les écritures

```text
fusion :   choisir (verrou, bref) ─► fusionner (SANS verrou) ─► valider (verrou, bref)
écriture :            commit ✓   commit ✓   commit ✓
recherche :      instantané …… instantané …… instantané ……
```

Pendant la fusion, d'autres validations peuvent **supprimer** des documents des segments
en cours de fusion (un fichier modifié). Au moment de valider la fusion, on compare les
suppressions actuelles de chaque segment d'origine à celles du départ ; chaque nouvelle
suppression est reportée sur le segment fusionné grâce à la table `remap`. `by_path`
est mis à jour de même. Si un segment d'origine a disparu entre-temps (tout supprimé),
la fusion est abandonnée et la politique recommencera.

Testé : un thread fusionne sans arrêt pendant qu'un autre modifie, supprime et ajoute
40 fois ; après chaque tour, les résultats sont identiques à une reconstruction.

---

## 8. Le watcher (`watch/`)

### 8.1 La FFI à la main (`watch/win32.rs`)

Cinq fonctions de `kernel32.dll`, déclarées avec les types de la documentation
Microsoft (`HANDLE` = pointeur, `DWORD` = `u32`, `BOOL` = `i32`) :

```rust
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(file_name: *const u16, desired_access: u32, share_mode: u32,
                   security_attributes: *mut c_void, creation_disposition: u32,
                   flags_and_attributes: u32, template_file: Handle) -> Handle;
    fn ReadDirectoryChangesW(directory: Handle, buffer: *mut c_void, buffer_length: u32,
                             watch_subtree: i32, notify_filter: u32, bytes_returned: *mut u32,
                             overlapped: *mut c_void, completion_routine: *mut c_void) -> i32;
    fn CancelSynchronousIo(thread: Handle) -> i32;
    fn GetCurrentProcess() -> Handle;
    fn SetPriorityClass(process: Handle, priority_class: u32) -> i32;
}
```

| Choix | Pourquoi |
|---|---|
| `FILE_FLAG_BACKUP_SEMANTICS` | obligatoire pour ouvrir un dossier |
| partage lecture + écriture + **suppression** | sans `FILE_SHARE_DELETE`, surveiller un dossier empêcherait de le renommer |
| appel **synchrone**, dans un thread à lui | pas d'`OVERLAPPED` ni de port de complétion : beaucoup moins de code `unsafe` |
| tampon de `u32` (64 Ko) | l'API exige un tampon aligné sur 4 octets ; 64 Ko est le maximum pour un dossier réseau |
| handle dans `OwnedHandle` (std) | fermé automatiquement, pas de `CloseHandle` à oublier |
| `CancelSynchronousIo` à l'arrêt | débloque l'attente ; répété toutes les 10 ms (le thread peut être entre deux attentes) |
| `BELOW_NORMAL_PRIORITY_CLASS` | `index` et `watch` laissent la main aux autres programmes |

Chaque bloc `unsafe` porte un commentaire `SAFETY` qui explique pourquoi il est correct
(chaîne terminée par zéro, tampon emprunté pendant tout l'appel synchrone, handle
possédé…). Le reste est du code sûr, en particulier le **décodage** des notifications,
qui lit des octets avec des bornes vérifiées :

```text
FILE_NOTIFY_INFORMATION, chaînées :
u32 décalage vers la suivante (0 : dernière) · u32 action · u32 longueur du nom (octets)
nom en UTF-16, relatif au dossier surveillé
actions : 1 créé · 2 supprimé · 3 modifié · 4 ancien nom · 5 nouveau nom
```

Un décalage qui boucle, sort du tampon ou n'est pas aligné arrête le décodage (testé
avec des octets abîmés). L'action n'est pas utilisée : chaque notification devient
« quelque chose a changé à ce chemin », et c'est la réconciliation qui décide.

Hors Windows (non testé, prévu pour plus tard), le watcher se rabat sur un rescan toutes
les 30 secondes : le reste du code est le même.

### 8.2 Ce que Windows ne dit pas

- **Débordement.** Si les changements arrivent plus vite qu'on ne les lit, Windows renvoie
  0 octet ou `ERROR_NOTIFY_ENUM_DIR` : on reparcourt **tout** le dossier.
- **Dossier renommé.** Windows annonce l'ancien et le nouveau nom du dossier, mais pas
  ses fichiers. La réconciliation de l'ancien chemin (qui n'existe plus) retire ses
  documents ; celle du nouveau les ajoute. Testé avec le vrai watcher.
- **Dossier exclu.** Un changement dans `.git` ou `node_modules` est filtré avant même
  le regroupement.

### 8.3 Le regroupement des rafales (`Debouncer`)

Un enregistrement dans Word produit une dizaine d'événements en quelques centaines de
millisecondes (fichier temporaire, renommages, écritures). Le `Debouncer` accumule les
chemins et ne les rend que quand le dossier est **calme depuis 1,5 s**, ou au plus
**10 s** après le premier changement (pour qu'une copie de plusieurs minutes ne
retarde pas tout). Les chemins sont dédoublonnés, et un chemin dont un dossier parent
est déjà dans la liste est retiré :

```text
reçu : cours\a.txt, cours, cours b\x.txt, cours\a.txt
rendu : cours, cours b\x.txt
```

(Dans un `BTreeSet<PathBuf>`, les chemins sont triés composant par composant : un dossier
vient juste avant tout son contenu.)

Le lot entier est réconcilié en **une passe et une validation**. Au-delà de 256 chemins,
on reparcourt la racine, ce qui coûte moins cher que 256 parcours.

### 8.4 La boucle (`watch::run`)

1. Le watcher démarre **avant** la réconciliation de départ : un changement survenu
   pendant celle-ci n'est pas perdu.
2. Chaque lot est réconcilié ; les fichiers ouverts ailleurs sont reprogrammés.
3. Après une validation, la politique de fusion tourne dans un **thread à part** : les
   changements suivants n'attendent pas la fusion. Si une validation arrive pendant une
   fusion, une nouvelle fusion est lancée quand la précédente se termine.

`watch::run` est dans `indexfiles-core`, et rapporte ce qu'il fait par des
`WatchEvent` : l'interface du jalon 6 l'utilisera telle quelle (affichage, icône de
notification…), sans passer par la CLI.

**Arrêt** : Ctrl+C tue le processus. C'est sans danger : chaque validation est
atomique, et le lancement suivant rattrape le reste (section 5.4).

---

## 9. Purge du cache OCR

Le cache (jalon 4) garde le texte reconnu, sous une clé `chemin|taille|date[|page N]`.
`ocr::purge_cache` relit la première ligne (la clé) de chaque entrée et supprime celles
dont le fichier **n'existe plus** ou **a changé**. On découpe la clé par la droite, car
un chemin peut contenir `|`. Elle tourne à la fin de `index --ocr`, au démarrage de
`watch --ocr` et après chaque lot avec des suppressions ou des modifications.

Prudence, comme en 6.2 : rien n'est supprimé si le dossier indexé est introuvable
(disque débranché), ni pour un fichier qu'on n'arrive pas à interroger pour une autre
raison qu'« absent ». Les entrées d'un autre dossier indexé sont laissées.

---

## 10. Format sur disque

- **Segments : inchangés**, version 2. Un segment ne sait rien des suppressions : il
  reste immuable, ce qui permet de le partager entre instantanés.
- **`MANIFEST` : version 2** (section 3), version 1 encore lue (version 3 depuis le
  jalon 18 : plusieurs racines ; version 4 depuis le jalon 19 : version de l'extraction). Le message d'erreur de
  version dit maintenant de quel fichier il s'agit (« segment au format 1 » ou
  « manifeste en version 3 »).
- **Nouveau fichier `LOCK`** (vide), gardé d'une exécution à l'autre.

La règle de `CLAUDE.md` (« changer `VERSION` dans `store/segment.rs` ») ne couvrait que
les segments. Elle devient : changer `VERSION` dans `store/segment.rs` **ou**
`store/manifest.rs`, selon le fichier dont le format change, et mettre à jour
`docs/jalon2.md`, qui décrit maintenant les deux.

---

## 11. Ce qui a changé dans l'API de `indexfiles-core`

| Avant | Maintenant |
|---|---|
| `build_index` + `store::save` | toujours là (index en mémoire, ou remplacement complet) |
| — | `Index::open(dir, racine, ocr)`, `snapshot()`, `stage`, `commit`, `maybe_merge`, `compact`, `rebuild` |
| — | `sync(&index, chemin, &options)`, `sync_paths(&index, &[chemins], &options)` → `SyncReport` |
| — | `watch::run(index, &options, &WatchOptions, &stop, &mut on_event)`, `watch::Watcher` |
| `DiskIndex::docs() -> &[DocMeta]` | `-> impl Iterator<Item = &DocMeta>` (documents vivants) |
| `DiskIndex::term_count() -> usize` | `-> Result<usize>` (fusion des vocabulaires) |
| `segment_path()` | `segments() -> Vec<SegmentInfo>`, `failures()`, `ocr()` |
| `for_each_term(f(id, terme))` | `for_each_term(f(terme, &[ids]))` |
| — | `Index::rebuild_reason() -> Option<&Rebuild>` (`Obsolete`, `Unreadable`, `OtherRoot`, `OcrChanged`, `Requested`) |
| `StoreError` | + `Locked` (un autre écrivain), + `Busy` (index changé pendant chaque lecture) |

Tout reste indépendant de l'interface : l'explorateur de fichiers prévu à long terme
pourra demander « les fichiers indexés sous ce dossier » (`Index::known`) ou réagir aux
`WatchEvent`.

---

## 12. Essais

Version release, sur ce laptop, toujours avec un `--index-dir` temporaire.

**La documentation HTML de Rust** (`D:\Rust\…\share\doc\rust\html`, des dizaines de
milliers de pages), premier passage :

| Observation | Résultat |
|---|---|
| Mémoire du processus pendant l'indexation | **135 Mo**, stable (budget de 64 Mo par lot, puis segment validé) |
| Priorité | `BelowNormal` (vérifié dans le gestionnaire de processus) |
| Débit | limité par le disque : 20 s de CPU en 13 min. C'est la lecture à froid et l'analyse antivirus de chaque fichier, déjà notées au jalon 2 ; pas le moteur |
| **Processus tué en pleine indexation** (`taskkill /F`) | index intact et cherchable : 7 902 documents dans 2 segments validés. Leur taille et leur date y sont : le lancement suivant les classera « inchangés » sans les rouvrir (le cas mesuré ci-dessous sur `alloc`) ; je n'ai pas attendu la fin de cette reprise |
| Ouvrir cet index partiel (2 segments, 23 Mo) | 113 à 146 ms |
| `iterator trait` | 214 résultats en 12 ms |
| `itérateur~` (approchée forcée, 35 771 termes, 2 segments) | 7 312 résultats en 45 ms |

**Une copie de `html\alloc`** (378 pages, segment de 5,7 Mo) :

| Opération | Résultat |
|---|---|
| Première indexation | 2 s |
| Deuxième passe, rien n'a changé | **38 ms** (378 fichiers interrogés, aucun ouvert) |
| Un fichier supprimé, puis `index` | 27 ms, 1 suppression notée dans le manifeste, aucun segment écrit |
| `allocator` (exacte) avant / après la suppression | 0,44 ms / 0,35 ms : la vérification « terme vivant » ne coûte rien |
| `alocator` (approchée) avant / après | 0,97 ms / 3 ms : la table des termes vivants du segment est calculée une fois par processus (≈ 2 ms pour 5,7 Mo) |

**Le corpus de test**, avec `watch` : une création de fichier et un renommage de dossier
apparaissent dans l'index **environ 2 s** après le changement (1,5 s de calme attendu,
puis la passe), et un `index` lancé pendant ce temps est refusé par le verrou.

---

## 13. Les tests ajoutés (180 au total, tous verts)

Le test central, `incremental_identique_a_une_reconstruction`, travaille sur une **copie**
du corpus et compare après chaque étape l'index tenu à jour avec un index
**reconstruit de zéro** : mêmes documents, même longueur moyenne, et pour 29 requêtes
(mots, phrases, négations, fautes de frappe, `-mot` seul) les mêmes résultats, **scores
au bit près** et localisations. Étapes : première indexation ; passe sans changement
(aucune relecture, aucune validation, illisibles non réessayés) ; ajout, modification,
suppression, renommage, dossier supprimé ; retour d'un fichier ; relecture par un autre
lecteur ; fusion complète.

| Test | Ce qu'il vérifie |
|---|---|
| `budget_memoire_et_politique_de_fusion` | un segment par fichier avec un budget minuscule, puis fusions par 4 ; résultats inchangés |
| `reconstruction_complete_validee_d_un_coup` | `rebuild` : plusieurs segments, une seule validation |
| `crash_avant_la_validation` | segment écrit mais jamais validé, manifeste temporaire abîmé : invisibles, puis supprimés |
| `un_seul_ecrivain_a_la_fois` | second `Index::open` refusé (`Locked`), accepté après |
| `autre_dossier_ou_autre_ocr_reconstruit` | changement d'option OCR ou de dossier : reconstruction, ancien index lisible d'ici là |
| `dossier_disparu_ne_vide_pas_l_index` | racine introuvable : erreur, aucun document perdu |
| `recherches_pendant_les_validations` | 4 threads cherchent pendant 30 validations et des fusions : toujours exactement une version du fichier |
| `lecteur_d_un_autre_processus_pendant_les_validations` | réouvertures depuis le disque pendant validations et fusions : jamais d'échec (il échouait une fois sur huit avant la correction de la section 5.5) |
| `segment_vraiment_absent_signale_abime` | segment supprimé à la main, sans écrivain : « index abîmé » au deuxième essai, pas de boucle |
| `ancien_format_reconstruit_au_fil_de_l_eau` | index au format 1 : `Obsolete`, ancien segment supprimé, reconstruction interrompue puis reprise, identique à une reconstruction |
| `index_plus_recent_jamais_touche` | index d'une version plus récente : `Index::open` refuse, aucun fichier supprimé |
| `fichier_ouvert_par_un_autre_programme` | fichier ouvert sans partage : ancienne version gardée, `retry`, relu ensuite |
| `le_watcher_suit_les_changements` | **vrai watcher** : création, modification, suppression, dossier renommé, renommage de casse, dossier exclu ; puis identique à une reconstruction |
| `renommage_de_casse` | `moyenne.py` → `MOYENNE.py`, signalé sous l'ancien ou le nouveau nom : un seul document |
| `un_lot_de_chemins_une_seule_validation` | 21 chemins réconciliés : une validation, un segment |
| `fusion_pendant_les_modifications` | fusions en continu pendant 40 modifications : identique à une reconstruction à chaque tour. **Test de fumée** : rien ne garantit qu'une suppression tombe pendant une fusion, le report des suppressions n'y est donc pas forcément exercé à chaque passage |
| `validation_vide_sans_effet` | aucune génération pour rien |

Tests unitaires : manifeste (aller-retour, version 1, chaque octet abîmé détecté, nom de
segment dangereux, segment cité deux fois), politique de fusion (niveaux, suppressions),
décodage des notifications (y compris abîmées), regroupement (calme, attente maximale,
parents), nouveaux essais bornés, clé du cache OCR et purge, motifs par préfixe,
casse réelle et préfixes de chemins sans casse, curseur de table.

---

## 14. Limites connues

- **Clés sans accents « périmées ».** La fusion garde, par clé sans accents, la liste
  des termes associés, pas les documents qui ont produit l'association. Si le seul
  document contenant `données` (clé `donne` → terme `don`) est supprimé alors qu'un autre
  contient `don`, la requête `donnee` trouve encore ce dernier, là où une reconstruction
  basculerait sur la recherche approchée. Le résultat reste raisonnable (c'est bien le
  mot tapé) ; seule une reconstruction (`index --full`) l'efface. L'équivalence avec une
  reconstruction, testée au bit près sur le corpus, a donc cette exception.
- **Les segments sont lus en entier en mémoire** (choix du jalon 2). La RAM de
  `search` et de `watch` est la taille de l'index sur disque. À mesurer au jalon 7, où
  une lecture à la demande par blocs pourrait remplacer la lecture complète. **Fait au
  jalon 7** (`jalon7.md`, section 8) : les postings sont lus à la demande.
- **La première recherche approchée** après des suppressions décode les listes de
  documents de chaque segment concerné, une fois (table des termes vivants). Les
  fusions réduisent ce coût, puisqu'elles effacent les suppressions.
- **Dossiers réseau** : `ReadDirectoryChangesW` y marche, mais sans garantie (dépend du
  serveur). Non testé.
- **Hors Windows**, le watcher ne fait qu'un rescan toutes les 30 s (non testé).
- **Un seul dossier indexé par dossier d'index**, comme avant.
- **Casse** : la conversion « sans casse » utilise `to_lowercase` de Rust, très proche
  mais pas identique à la table de NTFS pour quelques lettres exotiques.
- **Chemins de plus de 260 caractères** : toujours pas testés (jalon 7). Testés au jalon 7 (`jalon7.md`, section 10).

---

## 15. Comment tester

```powershell
cargo test --workspace                     # 180 tests
cargo test -p indexfiles-core --test incremental   # ceux du jalon 5

# Sur une copie, avec un dossier d'index temporaire :
$t = "$env:TEMP\ixf5"; Remove-Item -Recurse -Force $t -ErrorAction Ignore
Copy-Item -Recurse tests\fixtures\corpus "$t\corpus"
cargo run -q -p indexfiles-cli -- index "$t\corpus" --index-dir "$t\idx"
cargo run -q -p indexfiles-cli -- index "$t\corpus" --index-dir "$t\idx"   # 0 relu
cargo run -q -p indexfiles-cli -- watch "$t\corpus" --index-dir "$t\idx"   # laisser tourner

# Dans un autre terminal, pendant le watch :
Set-Content "$t\corpus\notes\zeb.txt" "Zébulon découvre la convolution"
cargo run -q -p indexfiles-cli -- search zebulon --index-dir "$t\idx"      # trouvé
Rename-Item "$t\corpus\notes" notes2
cargo run -q -p indexfiles-cli -- search zebulon --index-dir "$t\idx"      # notes2\zeb.txt
cargo run -q -p indexfiles-cli -- index "$t\corpus" --index-dir "$t\idx"   # refusé : watch tourne
cargo run -q -p indexfiles-cli -- stats --index-dir "$t\idx"               # segments, suppressions
```

Puis, sur tes vrais fichiers : **un `indexfiles index <dossier>` suffit**. Un ancien
index (format 1) est reconstruit tout seul, avec un message, et une interruption reprend
où elle en était (section 6.5) ; les fois suivantes, seuls les changements sont traités.
(Au 12/11, `%LOCALAPPDATA%\IndexFiles` n'existe plus sur ce laptop : le premier `index`
sera donc une première indexation ordinaire.)

Attention à `--ocr` : c'est une propriété de l'index. Un `watch` lancé sans `--ocr` sur
un index construit avec `--ocr` (ou l'inverse) déclenche une reconstruction complète.
Passe la même option à `index` et à `watch`.

---

## 16. Suite : jalon 6 (sur demande)

L'interface Tauri 2 + Vue 3, fenêtre type Spotlight :

- un raccourci global ouvre une fenêtre sans bordure, recherche au fil de la frappe ;
- le cœur est appelé **directement** (pas de sous-processus) : un `Arc<Index>` ouvert au
  démarrage, `watch::run` dans un thread, chaque frappe cherche dans `snapshot()` ;
- résultats avec extrait surligné (texte échappé contre le XSS) et localisation ;
  ouverture du fichier à la bonne page ou ligne quand le format le permet ;
- permissions Tauri réduites au strict nécessaire ; aucune requête réseau ;
- à trancher à ce moment : extraits (il faut relire le passage dans le fichier, l'index
  ne stocke pas le texte), packaging de Tesseract, lancement au démarrage de Windows.
