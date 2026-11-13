# Jalon 8 : performance, suite

Statut : **terminé**. Ce jalon reprend les pistes laissées par le jalon 7 (section 12 de
[`jalon7.md`](jalon7.md)) : l'analyse sur plusieurs threads, la négation seule, l'ouverture
de l'index et le pic de mémoire de la fusion. Même méthode qu'au jalon 7 : mesures avec le
banc d'essai (`crates/bench`), à chaud, en alternant l'ancien et le nouveau binaire, sur
le même portable (Intel Core i5-12450H, 12 cœurs logiques, 16 Go, Windows 11, antivirus
actif).

« Avant » désigne le code du jalon 7 (commit `f0ca19a`), compilé et lancé dans les mêmes
conditions le même jour. La machine était plus chargée qu'au jalon 7 : certaines mesures
« avant » diffèrent des chiffres de `jalon7.md`.

---

## 1. Résumé

| mesure | avant (jalon 7) | après |
|---|---|---|
| indexation, 20 003 fichiers, **3 threads** (à chaud) | 26 à 37 s | **18 à 22 s** |
| indexation, 20 003 fichiers, **1 thread** (à chaud) | 37 à 49 s | 38 à 48 s (inchangé) |
| pic de mémoire de l'indexation, 1 thread | 250 Mo | **220 Mo** |
| pic de mémoire de l'indexation, 3 threads | 250 à 259 Mo | 257 à 268 Mo (légère hausse, voir 2.4) |
| ouverture de l'index synthétique (101,7 Mo) | 267 ms | **97 ms** |
| ouverture de l'index de la doc Rust (167,7 Mo) | 430 ms | **145 ms** |
| négation seule `-cours` (9 393 résultats) | 2,3 à 2,5 ms | **0,2 ms** |
| négation seule `-iterator` (63 734 résultats) | 23 à 36 ms | **0,55 ms** |

Les fourchettes viennent de lancements alternés de l'ancien et du nouveau binaire : la
machine était chargée par d'autres programmes, et la même passe a varié de 30 % d'un
lancement à l'autre. Les écarts plus petits que cette marge ne sont pas comptés comme des
gains.

Ce qui a été fait, dans l'ordre des commits :

1. **CRC en slicing-by-16** et **rang des chemins** pour les égalités de score
   (sections 3 et 4) ;
2. **postings écrits au fil de l'eau** pendant la fusion et l'écriture d'un lot (section 5) ;
3. **analyse dans les threads d'extraction** (section 2).

Le format sur disque **n'a pas changé** : aucun `VERSION` à modifier, un index du jalon 7
s'ouvre tel quel, et l'index du banc (101,7 Mo) écrit par le nouveau code, une fois compacté
en un seul segment, est **identique octet pour octet** à celui du jalon 7.

---

## 2. Analyse sur les threads d'extraction

### 2.1 Le problème

Au jalon 7, l'extraction (lecture, décodage PDF/DOCX/PPTX) passait sur 3 threads, mais
l'analyse (découpage, racinisation, positions) restait sur le thread appelant, parce
qu'elle remplissait directement l'index en mémoire, qui n'a qu'un propriétaire. Avec 3
threads, le thread appelant n'attendait plus que 4 s : l'analyse (22 s) était devenue la
limite.

Deux façons de la paralléliser :

| idée | défaut |
|---|---|
| un index en mémoire par thread, fusionnés à l'écriture du segment | les identifiants de documents dépendraient du thread qui a lu chaque fichier : segments différents d'une exécution à l'autre ; fusion des vocabulaires à écrire |
| **couper l'analyse en deux** : la partie pure sur les threads, l'ajout à l'index sur le thread appelant | le document analysé doit voyager d'un thread à l'autre |

La seconde garde la propriété la plus utile du jalon 7 : les documents entrent dans
l'index **dans l'ordre du parcours**, et les segments sont identiques octet pour octet
quel que soit le nombre de threads (le test `extraction_parallele_identique_a_la_sequentielle`
le vérifie toujours, avec 1, 2 et 4 threads et trois budgets mémoire).

### 2.2 Les structures (`core/src/index/analyzed.rs`)

```rust
pub struct AnalyzedDoc {
    language: Language,
    token_count: u32,
    locations: LocationMap,     // débuts de page, de ligne…
    terms: String,              // termes distincts, bout à bout, ordre de 1re occurrence
    ends: Vec<u32>,             // fin du terme i dans `terms`
    positions: Vec<Vec<u32>>,   // positions du terme i
    key_terms: Vec<u32>,        // clés sans accents : (terme i, clé),
    keys: String,               //   une par forme écrite distincte
    key_ends: Vec<u32>,
    analyzer: u64,              // numéro de l'analyseur (un nouveau à chaque remise à zéro)
    term_refs: Vec<u32>,        // numéro du terme i chez l'analyseur
    form_refs: Vec<u32>,        // numéro de chaque forme chez l'analyseur
}

pub struct Analyzer {                                   // un par thread
    id: u64,                                            // numéro unique (compteur global)
    words: [FxHashMap<Box<str>, Option<u32>>; 2],       // token brut → forme, par langue
    forms: Vec<Form>,                                   // forme → (terme, clé sans accents)
    term_ids: FxHashMap<Box<str>, u32>,                 // terme → numéro propre à l'analyseur
    term_text: Vec<Box<str>>,
    term_slot: Vec<(u32, u32)>,                         // terme → (document, rang dans le document)
    form_seen: Vec<u32>,                                // forme → dernier document où elle a été vue
    stamp: u32,                                         // numéro du document en cours
    …
}
```

- **`Analyzer::analyze`** ne touche à aucun état partagé : il rend un `AnalyzedDoc`
  autonome. Son cache (`words`) joue le rôle du cache de mots du jalon 7, mais il
  appartient au thread, plus au lot.
- **Plus de table de hachage par token pour les positions.** Le jalon 7 rangeait chaque
  position dans une `HashMap<TermId, Vec<u32>>` propre au document. Ici, chaque terme
  connu de l'analyseur a une case `term_slot[terme] = (document, rang)` : si le numéro de
  document est celui du document en cours, le terme a déjà son rang ; sinon, il en reçoit
  un. C'est un accès à un tableau au lieu d'un hachage, et rien n'est à remettre à zéro
  entre deux documents (un numéro ancien veut dire « pas encore vu »). Même chose pour les
  formes écrites (`form_seen`), qui décident quelles clés sans accents envoyer.
- **Les termes voyagent en texte**, bout à bout dans une seule `String` : une allocation
  par document, pas une par terme.
- **`InMemoryIndex::add_analyzed`**, sur le thread appelant, trouve l'identifiant de
  chaque **terme distinct** du document (et non plus de chaque token), puis range les
  listes de positions déjà prêtes. Pour éviter même ce hachage de texte, le lot garde,
  par analyseur, une table `Link` :

  ```rust
  struct Link { terms: Vec<TermId>, forms: Vec<bool> }   // dans InMemoryIndex : links: FxHashMap<u64, Link>
  ```

  `terms[r]` est l'identifiant dans le lot du terme `r` de l'analyseur (ou « inconnu »),
  `forms[f]` dit si la clé sans accents de la forme `f` est déjà enregistrée. Un terme déjà
  vu coûte un accès à un tableau. Ce n'est qu'un raccourci : un nouveau lot ou un analyseur
  remis à zéro (nouveau numéro) repart d'une table vide, et le texte du terme reste
  envoyé pour ce cas. Ces tables (quelques octets par terme) ne comptent pas dans
  l'estimation de la mémoire, qui ne doit dépendre que des documents (2.3).
- **Le cache de l'analyseur est borné** (16 Mo estimés, `CACHE_BYTES`) et vidé entre deux
  documents s'il dépasse. Il n'est pas compté dans le budget du lot (voir 2.3). Le vider
  ne change pas le résultat, seulement le temps.

### 2.3 Pourquoi le résultat est exactement le même

1. **L'analyse d'un mot ne dépend que du mot et de la langue du document.** Que le mot
   sorte du cache d'un thread, d'un autre, ou soit racinisé de nouveau, le terme et la clé
   sans accents sont les mêmes. Un test (`meme_resultat_avec_ou_sans_cache`) compare un
   analyseur qui a déjà vu d'autres documents, dans les deux langues, à un analyseur neuf,
   et après avoir vidé son cache.
2. **Les numéros de termes en mémoire** suivent l'ordre de première apparition : le
   document envoie ses termes dans l'ordre de leur première occurrence, et les documents
   arrivent dans l'ordre du parcours. C'est l'ordre du jalon 7. (Sur disque, de toute
   façon, l'identifiant d'un terme est son rang alphabétique.)
3. **L'estimation de la mémoire du lot**, qui décide quand écrire un segment, ne dépend
   que de la suite des documents. Elle ne compte plus le cache de mots (qui dépendrait du
   thread qui a vu un mot le premier) : c'est le seul changement de comportement. Les lots
   sont donc un peu plus gros qu'au jalon 7 pour le même budget, et les petits segments
   intermédiaires sont découpés autrement ; l'index final, une fois compacté, est
   identique octet pour octet (voir 2.4).
4. **Une panique dans l'analyse** (comme dans un extracteur, jalon 7) devient un fichier
   illisible, et l'analyseur du thread est remplacé par un neuf : son cache a pu être
   interrompu au milieu d'une mise à jour.

### 2.4 Effet

Corpus synthétique (20 003 fichiers), à chaud : première indexation et reconstruction
complète, sur deux séries de lancements alternés (2 à 4 passes par ligne). L'attente est
celle du thread appelant.

| version | threads | total | ajout au lot | attente | pic de mémoire |
|---|---|---|---|---|---|
| jalon 7 | 3 | 25,6 à 37,4 s | (dans l'analyse) | 3,1 à 4,5 s | 250 à 257 Mo |
| jalon 8 | 3 | **18,3 à 22,3 s** | 1,5 à 2,0 s | 5,9 à 7,1 s | 257 à 268 Mo |
| jalon 7 | 1 | 37,0 à 49,0 s | (dans l'analyse) | — | 249 à 252 Mo |
| jalon 8 | 1 | 38,0 à 47,5 s | 1,3 à 1,7 s | — | **220 à 224 Mo** |

L'analyse elle-même (somme sur les threads) coûte autant qu'avant, 17 à 22 s : elle est
seulement répartie.

**Ce que la mesure a corrigé en chemin.**

- **Première version : recul avec 1 thread.** L'ajout au lot cherchait chaque terme par
  son texte dans le vocabulaire : 4,5 s de plus sur le thread appelant, et la passe à 1
  thread prenait 39,2 s contre 37,6 s. C'est pourtant le cas par défaut d'un portable à 4
  cœurs (`default_threads` : un quart des cœurs). D'où la table `Link`
  (`index/memory.rs`) : pour chaque analyseur qui lui envoie des documents, le lot garde
  la correspondance « numéro du terme dans l'analyseur → identifiant dans le lot ». Un
  terme déjà vu coûte un accès à un tableau, et une forme écrite déjà enregistrée n'est
  pas recherchée du tout. Ce n'est qu'un raccourci : rien n'y est jamais faux, au pire
  absent (nouveau lot, ou analyseur remis à zéro, qui reçoit un nouveau numéro). Ajout au
  lot : **4,5 → 1,5 s**.
- **La file était trop courte.** Les résultats sont traités dans l'ordre du parcours : un
  gros fichier (un polycopié de 400 pages, un journal de 3 Mo) retient tous ceux qui le
  suivent. Avec 2 fichiers en cours par thread (jalon 7), les threads attendaient derrière
  lui : avec 3 threads, le thread appelant attendait 13 s, et les threads eux-mêmes
  n'étaient occupés qu'à moitié. On est passé à 8 par thread (`IN_FLIGHT_PER_THREAD`),
  dans la même version que `Link` : avec les deux, l'attente tombe à 6 à 7 s et la passe
  de 26 s à 18 à 22 s. La part de chacun dans ce gain n'a pas été mesurée séparément. La borne en octets (la moitié du
  budget mémoire) ne change pas : la mémoire en attente reste bornée.
- **Essai écarté : un cache plus petit.** Avec 8 Mo de cache par analyseur au lieu de 16,
  et un quart du budget pour les fichiers en attente, le pic à 3 threads baissait (236 à
  242 Mo), mais l'analyse remontait de 4 s (les mots sont racinisés plus souvent) et
  l'attente doublait. On a gardé 16 Mo et la moitié du budget.

**Le pic à 3 threads n'a pas baissé.** La fusion au fil de l'eau (section 5) gagne ~57 Mo,
mais il était déjà de 257 Mo avec 2 fichiers par thread, avant la file plus profonde :
les trois caches d'analyse (jusqu'à 16 Mo chacun) suffisent à l'expliquer, et l'essai à
8 Mo le confirme. C'est même une légère hausse par rapport au jalon 7 (250 à 259 Mo). À 1 thread, le cas du portable modeste, le pic baisse bien de 250 à 220 Mo.

**Le résultat est le même.** Le test des segments identiques avec 1, 2 et 4 threads
passe. Comme le cache de mots ne compte plus dans le budget du lot, les lots ne sont plus
découpés au même document qu'au jalon 7 : l'index du banc se termine en 2 segments au
lieu d'un. Une fois compacté (`indexfiles-bench compact`, nouvelle commande), il est
**identique octet pour octet** à l'index écrit par le jalon 7.

---

## 3. Négation seule : le rang des chemins

### 3.1 Le problème

À score égal, les résultats sont classés par chemin. Une négation seule (`-iterator`)
donne à tous ses résultats le score 0 : le classement compare alors les chemins de
dizaines de milliers de documents, composant par composant (`Path::cmp`). Sur la doc Rust,
`-iterator` (63 734 résultats) prenait 23 à 36 ms, presque tout dans le tri.

### 3.2 La solution

```rust
trait IndexRead {
    /// ranks[doc] : rang du document dans l'ordre des chemins, si l'index le garde.
    fn path_ranks(&self) -> Option<&[u32]> { None }
}
// dans DiskIndex :
path_ranks: OnceLock<Vec<u32>>,
```

- **Un instantané ne change jamais** : on trie ses documents par chemin **une fois**, à la
  première recherche qui en a besoin, et l'on garde le rang de chacun (4 octets par
  document). Comparer deux chemins devient comparer deux entiers.
- **Avec des comparaisons qui ne coûtent rien**, `search_top` sélectionne directement les
  50 meilleurs (score, rang) en temps linéaire (`select_nth_unstable_by`), puis ne trie
  qu'eux. Au jalon 7, on évitait justement la sélection directe parce que chaque
  comparaison de chemins était chère (`jalon7.md`, 9.1).
- **Seulement au-delà de 1 000 résultats** (`PATH_RANKS_FROM`) : en dessous, comparer
  quelques chemins coûte moins que de calculer les rangs la première fois.
- **L'index en mémoire** (qui change à chaque document ajouté) n'en garde pas : il
  compare les chemins. Un test construit 3 000 documents ajoutés dans un ordre sans
  rapport avec celui des chemins, et vérifie que l'index sur disque (avec les rangs) rend
  exactement les mêmes résultats, dans le même ordre, que l'index en mémoire (sans), pour
  plusieurs requêtes et plusieurs `limit`.

Coût : la première recherche à plus de 1 000 résultats d'un instantané paie le tri de tous les
chemins, une fois (mesures en 3.3). Après une validation du watcher, le nouvel
instantané le refait.

### 3.3 Effet

Médianes sur 20 exécutions (`search_top(50)`, comme l'application), deux lancements
alternés de chaque binaire :

| index | requête | résultats | avant | après |
|---|---|---|---|---|
| synthétique | `-cours` | 9 393 | 2,3 à 2,5 ms | **0,21 à 0,22 ms** |
| doc Rust | `-iterator` | 63 734 | 35,7 à 36,3 ms | **0,54 à 0,56 ms** |
| doc Rust | `function`, tous les résultats triés | 37 317 | 91 à 96 ms | **8,7 ms** |
| doc Rust | `struct OR enum`, tous triés | 33 469 | 84 à 92 ms | **9,6 à 10,3 ms** |

Les autres requêtes ne bougent pas (moins de 1 000 résultats, ou peu d'égalités). La
première recherche qui calcule les rangs les paie une fois par instantané : **6 à 7 ms**
sur l'index synthétique, **31 ms** sur la doc Rust (mesuré à part par le banc, ligne
« rang des chemins »).

---

## 4. Ouverture de l'index : un CRC 16 octets à la fois

### 4.1 Le problème

L'ouverture d'un index prenait 267 ms (index synthétique, 101,7 Mo) et 430 ms (doc Rust,
167,7 Mo), à chaque recherche en ligne de commande et à chaque démarrage de
l'application. Depuis le jalon 7, les postings ne sont plus gardés en mémoire, mais leur
CRC est toujours vérifié à l'ouverture : tout le fichier est relu.

La piste notée au jalon 7 était de **reporter** cette vérification en arrière-plan. Elle
affaiblit une garantie documentée (un fichier abîmé est refusé à l'ouverture) : une
recherche en ligne de commande se termine avant qu'une vérification en arrière-plan ait
fini, et une fusion pourrait recopier des postings abîmés dans un nouveau segment au CRC
valide. Avant de choisir, on a regardé **où** passait le temps : dans le calcul du CRC
lui-même, un octet à la fois.

### 4.2 Slicing-by-16 (`core/src/store/crc32.rs`)

Le CRC-32 est **linéaire** : l'effet d'un octet sur le CRC ne dépend que de sa valeur et
du nombre d'octets qui le suivent. La version classique traite un octet par étape, avec
une table de 256 valeurs, et chaque étape attend le résultat de la précédente.

```rust
const TABLES: [[u32; 256]; 16]   // TABLES[k][b] : effet de l'octet b suivi de k octets nuls
```

Par bloc de 16 octets : les 4 premiers sont combinés au CRC courant, puis chacun des 16
octets donne son effet par une table (la table `15 - j` pour l'octet `j`), et les 16 effets
se combinent par « ou exclusif ». Les 16 lectures de table sont indépendantes : le
processeur les mène de front. Les tables (16 Ko) sont calculées à la compilation
(`const`), toujours sans dépendance.

Les valeurs sont **exactement** celles de la version à une table : le format ne change
pas. Un test compare les deux versions sur toutes les longueurs de 0 à 100 octets, à deux
alignements, et en morceaux de 1, 7, 15, 16, 17 et 333 octets.

La vérification reste **complète, à l'ouverture** : aucune garantie n'est affaiblie, et la
piste du report n'est plus utile.

### 4.3 Effet

Médiane des ouvertures répétées (`indexfiles-bench search`), deux lancements alternés :

| index | avant | après |
|---|---|---|
| synthétique, 1 segment de 101,7 Mo | 267 à 270 ms | **97 ms** |
| doc Rust, 2 segments, 167,7 Mo | 429 à 436 ms | **144 à 146 ms** |

Seul le CRC a changé entre les deux mesures : c'était bien lui qui coûtait les deux tiers
de l'ouverture. Ce qui reste : relire les fichiers depuis le cache de Windows, décoder la
table des documents (19 226 ou 65 528 chemins), et le CRC lui-même (plus rapide, mais non nul :
son débit n'a pas été mesuré à part). La mémoire après ouverture n'a pas bougé (30 et 42 Mo).

---

## 5. Fusion : les postings écrits au fil de l'eau

### 5.1 Le problème

Une fusion recopie les postings de plusieurs segments dans un nouveau. Au jalon 7, le
segment fusionné était construit **entièrement en mémoire** (`SegmentWriter::postings`,
un `Vec<u8>`), puis écrit section par section. Pour la fusion finale du banc, ce sont
~100 Mo de postings tenus en mémoire au moment de la fusion, en plus de tout le reste.

### 5.2 La solution (`core/src/store/segment.rs`)

Les POSTINGS sont la **première** section du fichier, juste après l'en-tête, qui a une
taille fixe. On peut donc les écrire **dans le fichier temporaire du segment** au fur et
à mesure, terme par terme :

```rust
trait PostingsSink { fn put(&mut self, bytes: &[u8]) -> io::Result<()>; }
impl PostingsSink for Vec<u8>                 // en mémoire (tests, `segment::encode`)
struct FileSink { out: BufWriter<File>, crc: Crc32 }   // dans le fichier, CRC au passage

struct SegmentWriter<S: PostingsSink = Vec<u8>> {
    sink: S, postings_len: usize,
    terms: strtable::Writer, unaccented: strtable::Writer,   // petits : en mémoire
    docs: Vec<u8>, positions: Vec<u8>, count: usize, …        // le terme en cours
}
```

- **`add_posting(doc, positions)`** encode un posting dans les tampons du terme en cours ;
  **`finish_term(terme)`** envoie le terme complet au fichier et note sa place dans le
  vocabulaire. Un terme sans posting vivant (tous ses documents supprimés) n'est pas écrit.
- **À la fin**, `finish` écrit le vocabulaire, les clés sans accents, la table des
  documents, puis le pied, qui donne la position et le CRC de chaque section : celui des
  postings a été calculé au passage (`Crc32::update`, jalon 7). Puis `fsync`.
- **La fusion ne crée plus de `Vec<u32>` par posting** : les positions décodées d'un
  segment source vont directement dans l'encodeur.
- **L'écriture d'un lot** (`Index::stage`) passe par le même chemin : ses postings ne sont
  plus copiés en mémoire avant d'être écrits.
- **En cas d'erreur** pendant l'écriture, le fichier temporaire est supprimé tout de suite.
  Le reste de la sûreté ne change pas : nom temporaire, `fsync`, renommage, puis
  manifeste (jalon 5).

Un test écrit le même index en mémoire et dans un fichier, au fil de l'eau : les deux sont
**identiques octet pour octet**. Et l'index complet du banc, écrit par le nouveau code,
est identique à celui du jalon 7.

### 5.3 Effet

Mesuré avant l'analyse parallèle, pour isoler l'effet (corpus synthétique, 3 threads, à
chaud) :

| | avant | après |
|---|---|---|
| pic de mémoire du processus | 259 Mo | **202 Mo** |
| écriture des lots | 4,4 s | 3,0 s |
| fusions | 3,4 s | 1,7 s |

Les temps d'écriture et de fusion viennent d'un seul lancement chacun : ils vont dans le
bon sens (moins de copies, plus de `Vec<u32>` par posting), mais l'écart reste proche du
bruit de la machine. L'index produit (101,7 Mo) est identique octet pour octet à celui du
jalon 7.

---

## 6. Résultats finaux

| mesure | jalon 6 | jalon 7 | jalon 8 |
|---|---|---|---|
| première indexation, 20 003 fichiers, 3 threads, à chaud | 121 s | 26 à 37 s | **18 à 22 s** |
| même chose, 1 thread | — | 37 à 49 s | 38 à 48 s |
| pic de mémoire de l'indexation | 400 Mo | 250 à 259 Mo | 257 à 268 Mo (3 threads), **220 Mo** (1 thread) |
| ouverture, index synthétique | — | 267 ms | **97 ms** |
| ouverture, doc Rust | — | 430 ms | **145 ms** |
| `-iterator` (63 734 résultats) | 23,5 ms | 23 à 36 ms | **0,55 ms** |

Les chiffres du jalon 6 et la première colonne du jalon 7 viennent de `jalon7.md`
(machine moins chargée ce jour-là). Les requêtes de moins de 1 000 résultats, les
extraits et la recherche approchée n'ont pas changé : les tableaux de `jalon7.md`,
sections 11.2 à 11.4, restent valables.

**Non mesuré** : l'indexation de la doc Rust (66 000 fichiers HTML, 198 000 termes). Au
jalon 7, elle prenait 24 min à froid, limitée par l'antivirus (`jalon7.md`, section 3),
avec un pic de 258 Mo et 28 à 44 s d'analyse. La mesure du jalon 8 a été lancée, puis
arrêtée parce que la machine manquait de mémoire (d'autres programmes en usage). C'est
pourtant le corpus où le cache de l'analyseur (16 Mo) sera le plus souvent vidé, à cause
de la taille du vocabulaire : son effet sur l'analyse et sur le pic reste à mesurer.

---

## 7. Ce qui reste, et les pistes

> Jalon 9 : le pic à 3 threads (cache de mots compact), la file bloquée par un gros fichier
> et les rangs des chemins en avance ont été traités ; voir [`jalon9.md`](jalon9.md).

| point | constat | piste |
|---|---|---|
| pic de mémoire à 3 threads | 257 à 268 Mo : les caches d'analyse (jusqu'à 3 × 16 Mo) reprennent ce que la fusion a gagné | un cache commun en lecture seule, figé après les premiers documents, plus un petit cache par thread |
| attente du thread appelant | 6 à 7 s sur 20 : les résultats sont traités dans l'ordre, et un gros fichier retient la file | mettre de côté les gros fichiers, ou découper un gros PDF en pages analysées par plusieurs threads |
| taille/date sur le thread appelant | ~2 s de `fs::metadata` (fichiers nouveaux ou modifiés) | la faire dans les threads, avec l'extraction |
| première recherche à plus de 1 000 résultats | calcule les rangs des chemins (19 ms sur la doc Rust), une fois par instantané | les calculer en arrière-plan après l'ouverture, dans l'application |
| ouverture | 97 à 145 ms, dont la relecture de tout le fichier pour le CRC | rien de simple sans affaiblir la vérification (section 4.1) |
| phrase avec mots vides | 8 à 12 ms (`"returns an iterator over the"`) | toutes les positions de chaque terme sont décodées (jalon 7) |
| extrait d'un gros PDF | 56 ms (400 pages) | n'extraire que la page voulue (jalon 6) |
| mesures | la machine de développement est bruyante (± 30 %) | mesurer sur le PC fixe, ou répéter davantage |

---

## 8. Tests ajoutés

| test | ce qu'il vérifie |
|---|---|
| `analyzed::termes_dans_l_ordre_de_premiere_occurrence` | termes, positions, clés sans accents d'un document analysé |
| `analyzed::meme_resultat_avec_ou_sans_cache` | un analyseur qui a déjà servi (deux langues), ou vidé, donne le même résultat qu'un neuf |
| `query::rang_des_chemins_meme_ordre_que_les_chemins` | 3 000 documents : l'index disque (rangs) classe comme l'index en mémoire (chemins), pour plusieurs `limit` |
| `crc32::identique_a_la_version_octet_par_octet` | slicing-by-16 = version à une table, toutes longueurs, alignements et découpages |
| `analyzed::meme_segment_quels_que_soient_les_analyseurs` | un analyseur neuf par document, un seul, ou deux en alternance dont un remis à zéro : même segment, même estimation de la mémoire (vérifie la table `Link`) |
| `segment::ecrit_au_fil_de_l_eau_identique_a_la_memoire` | segment écrit dans un fichier au fil de l'eau = segment encodé en mémoire |

Les tests existants couvrent le reste : `extraction_parallele_identique_a_la_sequentielle`
(segments identiques octet pour octet avec 1, 2 et 4 threads, donc avec l'analyse
parallèle), les comparaisons de l'index sur disque à un index reconstruit de zéro
(jalon 5), et les tests de corruption (chaque octet abîmé est détecté, avec le nouveau
CRC). **224 tests** au total (218 au jalon 7).

---

## 9. Comment refaire les mesures

```powershell
cargo build --release -p indexfiles-bench
# Indexation : lancer deux fois (la première est souvent ralentie par l'antivirus)
target\release\indexfiles-bench index target\bench\synth --index-dir target\bench\idx-synth
target\release\indexfiles-bench index target\bench\synth --index-dir target\bench\idx-synth --threads 1
# Recherche et ouverture
target\release\indexfiles-bench search --index-dir target\bench\idx-synth --suite synth
target\release\indexfiles-bench search --index-dir target\bench\idx-rust --suite rust
# Comparer deux index octet pour octet, quel que soit leur découpage en segments
target\release\indexfiles-bench compact --index-dir target\bench\idx-synth
```

Le résumé de `search` a une ligne de plus, **rang des chemins** (premier calcul), et sa
colonne « sélection+tri » mesure l'étape de classement du moteur (`query::best`), et non
plus une copie de celle du jalon 7. Le tableau de `index` a une colonne de plus, **ajout au lot** : le temps du thread appelant
pour ranger les documents analysés. **Analyse** est maintenant, comme **lecture+extraction**,
la somme des temps des threads.

Pour comparer avec le jalon 7 : compiler le commit `f0ca19a` dans un autre dossier
(`CARGO_TARGET_DIR`) et alterner les deux binaires.
