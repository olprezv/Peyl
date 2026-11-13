# Jalon 7 : performance

Statut : **terminé**. Ce document explique comment on a mesuré, ce que les mesures ont
montré, chaque optimisation (structure de données, raison, effet mesuré) et ce qui
reste lent. Tous les chiffres viennent du banc d'essai décrit en section 2, sur le
portable de développement : Intel Core i5-12450H (12 cœurs logiques), 16 Go de RAM,
Windows 11, SSD, avec l'antivirus installé actif.

---

## 1. Résumé

| mesure | avant | après | gain |
|---|---|---|---|
| première indexation, 20 003 fichiers (cache chaud) | 121 s | **39 s** | 3,1× |
| passe sans changement, 20 003 fichiers | 3,6 s | **0,5 s** | 7× |
| passe sans changement, doc Rust (65 910 fichiers) | non mesuré | **0,9 à 1,4 s** | |
| pic de mémoire de l'indexation (20 003 fichiers) | 400 Mo | **248 Mo** | −38 % |
| mémoire après ouverture de l'index (19 226 documents) | 131 Mo | **30 Mo** | 4,4× |
| mot très fréquent, 9 833 résultats (`cours`) | 3,3 ms | **0,47 ms** | 7× |
| mot très fréquent, 37 317 résultats (doc Rust, `function`) | 59,8 ms (tout trier) | **2,0 ms** | 30× |
| recherche approchée, 198 000 termes (doc Rust) | 20–22 ms | **4–5 ms** | 4,5× |
| chemins de plus de 260 caractères | watcher en échec si le dossier indexé en a un | tout fonctionne | |

Ce qui a été fait, dans l'ordre :

1. un **banc d'essai** (`crates/bench`) et un corpus synthétique de 20 000 fichiers ;
2. des **mesures de départ**, phase par phase ;
3. l'analyse : **cache de mots partagé** et **hachage FxHash** ;
4. la passe sans changement : **date lue dans la liste du dossier** ;
5. l'indexation : **extraction en parallèle**, résultats remis dans l'ordre ;
6. la mémoire : **postings lus à la demande**, et segment écrit **section par section** ;
7. la recherche : **`search_top`** (seuls les meilleurs sont triés et localisés), et
   **vocabulaire mis à plat** pour la recherche approchée ;
8. les **chemins de plus de 260 caractères**, testés de bout en bout.

Le format sur disque **n'a pas changé** : aucun `VERSION` à modifier, un index du jalon 6
s'ouvre tel quel.

---

## 2. Méthode : le banc d'essai

### 2.1 La crate `indexfiles-bench`

Un binaire à part (`crates/bench`), qui n'ajoute **aucune dépendance** : il n'utilise que
celles déjà dans le dépôt (`clap`, `flate2`, `encoding_rs`, `indexfiles-core`). Pas de
`criterion`, pas de profileur à installer : les phases sont chronométrées à la main
(`std::time::Instant`), ce qui suffit à savoir où va le temps.

```
indexfiles-bench corpus  <dossier> [--files 20000] [--seed 7]
indexfiles-bench index   <corpus> --index-dir D [--threads N] [--touch N] [--no-rebuild] [--normal-priority]
indexfiles-bench extract <corpus> [--every N] [--stat-first]
indexfiles-bench search  --index-dir D --suite synth|rust [--runs 20]
```

- **`index`** : première indexation, passe sans changement, passe après modification
  de N fichiers (`--touch`), reconstruction à chaud. Pour chaque passe, le temps de
  chaque phase (voir 2.3), les octets lus, le débit, et le pic de mémoire du processus.
- **`extract`** : extraction et analyse **par type de fichier**, sans écrire d'index.
  C'est le profil de l'indexation.
- **`search`** : ouverture de l'index (temps, mémoire), puis chaque requête de la suite
  20 fois (médiane et 95ᵉ centile), découpée en phases ; puis les extraits des 8 premiers
  résultats (comme la fenêtre de l'application) et l'extrait du plus gros PDF.

`index` et `search` sont des **processus séparés** : le pic de mémoire de l'un ne pollue
pas l'autre. Le banc refuse de vider un dossier d'index qu'il n'a pas créé lui-même
(fichier témoin `.indexfiles-bench-index`) : il ne peut pas effacer l'index réel.

### 2.2 Les deux corpus

**Corpus synthétique** (`indexfiles-bench corpus`), 20 003 fichiers, 480 Mo, généré en
98 s. Il ressemble aux fichiers d'un étudiant ingénieur :

| type | fichiers | contenu |
|---|---|---|
| notes `.txt`/`.md` en français | ~8 000 | 10 à 250 phrases, fins de ligne CRLF |
| notes en anglais | ~3 000 | 10 à 250 phrases |
| code `.py`/`.rs`/`.c` | ~4 100 | fonctions, identifiants `mot_mot`, commentaires |
| PDF | 1 961 | 1 à 30 pages de 40 lignes, flux compressés |
| PDF « polycopiés » | 83 | 150 à 400 pages |
| DOCX / PPTX | 1 204 / 802 | paragraphes / 5 à 40 diapositives |
| gros journaux `.log` | 90 | 1 à 3 Mo |
| non pris en charge (`.exe`, `.zip`…) | 777 | octets aléatoires |
| chemins de plus de 260 caractères | 20 | dans une chaîne de dossiers aux noms longs |

- **Les mots** viennent des listes de référence Snowball du dépôt
  (`tests/fixtures/stem/*/voc.txt`), mélangées, puis tirées selon une **loi de Zipf**
  (exposant 1,07) : quelques mots très fréquents, une longue traîne de mots rares, comme
  dans un vrai texte. 40 % des mots sont des mots vides.
- **Des marqueurs** sont semés à fréquence connue (« transformée de Fourier », « cours »,
  « théorème de Pythagore », « binary search tree »…), et un mot rare (« zygomorphe »)
  est dans exactement 3 fichiers. Les requêtes de la suite `synth` ont ainsi un nombre de
  résultats prévisible, du très rare au très fréquent.
- **Les PDF, DOCX et PPTX** sont écrits par un petit module (`bench/src/formats.rs`) :
  PDF avec police Helvetica en WinAnsiEncoding et flux compressés en FlateDecode, archives
  ZIP en deflate. Un test vérifie que les extracteurs du moteur les relisent.
- **Déterministe** : même graine, mêmes fichiers. Les mesures avant et après une
  optimisation portent sur exactement le même corpus.

**Corpus réel** : la documentation HTML de Rust installée avec la chaîne de compilation
(`D:\Rust\rustup\toolchains\…\share\doc\rust\html`), **65 910 fichiers, 845 Mo**, en
anglais. Les balises HTML sont indexées comme du texte (le jalon 1 traite le HTML comme
du texte brut) : le vocabulaire est donc gros (198 000 termes), ce qui en fait un bon test
de résistance. 65 528 documents indexés (le reste : polices, images).

### 2.3 Les phases chronométrées

`SyncReport::timings` (nouveau, `core/src/sync.rs`) :

| phase | ce qui est compté |
|---|---|
| parcours | énumération des dossiers (`walkdir`) |
| taille/date | `fs::metadata` de chaque fichier |
| lecture+extraction | lecture des octets, décodage PDF/DOCX/PPTX ; avec plusieurs threads, **la somme** de leurs temps |
| analyse | tokenisation, racinisation, index en mémoire |
| attente | le thread qui analyse attend les threads d'extraction |
| écriture | encodage, écriture et validation des segments |

La mémoire du processus vient de `K32GetProcessMemoryInfo` (`watch/win32.rs`, le seul
fichier qui contient du code `unsafe`) : working set, pic de working set, mémoire privée.

---

## 3. Le piège de l'antivirus

Les premières mesures étaient incohérentes : la même indexation prenait 75 s, 121 s, 308 s
ou 425 s, et la phase « extraction » variait de 23 s à 380 s. Or le profil `extract`, qui
appelle **la même fonction sur les mêmes fichiers**, mesurait 25 s.

Hypothèses vérifiées une à une :

| hypothèse | test | résultat |
|---|---|---|
| la priorité basse ralentit l'extraction | même passe en priorité normale et basse | 383 s et 425 s : **non** |
| lire la date avant d'ouvrir le fichier déclenche une analyse antivirus | `extract --stat-first` | 30,3 s contre 28,4 s : **non** |
| quelques gros fichiers coûtent tout | trace des extractions de plus de 5 ms | seuls les gros PDF : **non** |
| la lecture à froid et l'antivirus | même binaire, deux lancements de suite | 302 s puis **75 s** : **oui** |

Le processus de l'antivirus (« Norl ») est celui qui consomme le plus de CPU sur la
machine. **La première lecture d'un fichier**, et souvent **le premier lancement d'un
binaire fraîchement compilé**, passent par son analyse. Ensuite, son cache et celui de
Windows rendent les lectures rapides.

Conséquences pour la méthode :

- toutes les comparaisons « avant / après » sont faites **à chaud** (binaire déjà lancé
  une fois, fichiers déjà lus), en **alternant** les variantes (1 thread, 3, 1, 3) ;
- la phase « analyse » (purement du calcul) sert de référence stable ;
- le temps à froid est donné à part, pour ce qu'il est.

Sur la doc Rust (66 000 fichiers HTML), l'antivirus ne garde pas les fichiers en cache :
**deux indexations de suite ont pris 24 min chacune**, dont 28 à 44 s d'analyse et le
reste en attente de lecture (débit 0,5 Mo/s). C'est la limite du disque et de
l'antivirus, pas du moteur : aucune optimisation du code ne la change. On n'a pas touché
aux réglages de l'antivirus.

---

## 4. Mesures de départ

### 4.1 Indexation (corpus synthétique, code du jalon 6, à chaud)

| passe | total | parcours | taille/date | extraction | analyse | écriture | fusions |
|---|---|---|---|---|---|---|---|
| première indexation | 120,6 s | 1,7 s | 6,2 s | 23,1 s | **81,6 s** | 4,9 s | 2,7 s |
| passe sans changement | 3,6 s | 0,9 s | **2,6 s** | — | — | — | — |

- Pic de mémoire : 400 Mo ; mémoire privée après indexation : 155 Mo.
- 19 226 documents, 31 467 termes, 1 segment de 101,7 Mo.

### 4.2 Profil de l'extraction et de l'analyse, par type

`indexfiles-bench extract`, tout le corpus, un seul thread :

| type | fichiers | taille | extraction | débit | analyse | débit |
|---|---|---|---|---|---|---|
| txt | 6 993 | 71,5 Mo | 3,9 s | 19,5 Mo/s | 20,0 s | 3,7 Mo/s |
| md | 3 978 | 41,3 Mo | 2,3 s | 19,0 Mo/s | 12,2 s | 3,5 Mo/s |
| pdf | 2 044 | 94,1 Mo | 13,5 s | 7,3 Mo/s | 26,4 s | 3,7 Mo/s |
| docx | 1 204 | 7,4 Mo | 1,4 s | 5,7 Mo/s | 4,3 s | 1,8 Mo/s |
| pptx | 802 | 10,8 Mo | 1,3 s | 8,4 Mo/s | 2,6 s | 4,4 Mo/s |
| code (c, py, rs) | 4 115 | 44,6 Mo | 2,3 s | ~20 Mo/s | 8,0 s | ~6 Mo/s |
| log (gros) | 90 | 137,2 Mo | 0,4 s | 377 Mo/s | 10,9 s | 13,2 Mo/s |

**Conclusion** : l'analyse coûte 3 à 4 fois plus que l'extraction, et elle est lente
(3,5 Mo/s pour du texte). C'est la première cible.

### 4.3 Recherche (corpus synthétique)

L'ouverture lisait tout le segment : **131 Mo** de mémoire après ouverture, pour un index
de 101,7 Mo. Les requêtes étaient déjà rapides, sauf les plus fréquentes, où le **tri**
dominait :

| requête | résultats | médiane | dont tri |
|---|---|---|---|
| `cours` | 9 833 | 3,3 ms | 1,4 ms |
| `-cours` | 9 393 | 2,8 ms | 2,8 ms |
| `laplace~` | 562 | 2,2 ms | (recherche approchée : 2,1 ms) |

---

## 5. Analyse : cache de mots partagé et FxHash

### 5.1 Ce que faisait l'analyse

Pour chaque token d'un document : chercher le token dans un cache `HashMap<&str,
Option<TermId>>` **propre au document** ; s'il est absent, l'analyser (minuscules,
mot vide ?, racinisation, accents) puis l'ajouter au vocabulaire. Puis ajouter la position
dans une `HashMap<TermId, Vec<u32>>` du document.

Deux coûts cachés :

1. **Le cache repartait de zéro à chaque document.** Le mot « transformée » était
   racinisé une fois par fichier qui le contient, alors que sa racine ne dépend que du mot
   et de la langue.
2. **SipHash.** Les `HashMap` de la bibliothèque standard hachent avec SipHash-1-3, conçu
   pour résister aux attaques par collisions (un serveur web qui reçoit des clés choisies
   par un adversaire). Il est lent sur des clés courtes, et l'indexation en fait des
   dizaines de millions (deux par token).

### 5.2 Ce qu'elle fait maintenant

```rust
pub struct InMemoryIndex {
    vocab: FxHashMap<String, TermId>,
    unaccented: FxHashMap<String, Vec<TermId>>,
    /// Token brut → terme, une table par langue, partagée par tout le lot.
    words: [FxHashMap<Box<str>, Option<TermId>>; 2],
    …
}
```

- **`words`** : une table par langue (le même mot brut donne une racine différente en
  français et en anglais), indexée par le token **tel qu'écrit** (`Calcul` et `calcul`
  sont deux entrées, qui mènent au même terme). Elle vit aussi longtemps que le lot en
  mémoire, c'est-à-dire jusqu'à l'écriture du prochain segment ; sa taille est comptée
  dans le budget mémoire (`48 + longueur` octets par entrée). L'index produit est
  **exactement le même** qu'avant : l'analyse d'un mot ne dépend que du mot et de la
  langue, et l'ajout au vocabulaire était déjà idempotent.
- **FxHash** (`core/src/hash.rs`, écrit de zéro) : le hachage du compilateur Rust. Par
  mot de 8 octets : une rotation, un « ou exclusif », une multiplication. Il n'offre
  aucune protection contre des collisions fabriquées ; le pire cas serait un fichier conçu
  pour ralentir sa propre indexation, ce qui n'est pas une menace pour un outil local. Les
  tables hors du chemin chaud gardent le hachage par défaut.

**Effet** : analyse **81,6 s → 31 s** sur le corpus synthétique (2,6×).

---

## 6. Passe sans changement : la date de la liste du dossier

Une passe sur un dossier déjà indexé (au démarrage de l'application, ou `index`) compare
la taille et la date de chaque fichier à celles de l'index. Elles étaient relues par
`fs::metadata` : sous Windows, c'est **ouvrir le fichier, lire ses attributs, le
refermer**. Sur 20 000 fichiers, 2,6 s sur 3,6.

Or l'énumération d'un dossier (`FindNextFileW`) renvoie **déjà** la taille et la date de
chaque entrée, et `walkdir` les garde (`DirEntry::metadata()` ne fait aucun appel système
sous Windows). Nouvelle fonction `walk::listed`, qui les rend avec chaque chemin.

**La précaution.** NTFS ne met à jour l'entrée d'un dossier qu'à la **fermeture** du
fichier : pour un fichier ouvert en écriture, elle peut être en retard. On ne s'en sert
donc que **dans un sens** :

| liste du dossier | décision |
|---|---|
| égale à l'index | inchangé, rien à lire |
| différente, ou fichier inconnu | `fs::metadata` comme avant, et c'est **elle** qui est enregistrée |

Et seulement lors d'un **parcours de tout le dossier indexé** : un lot du watcher vise
des fichiers qui viennent de changer, peut-être encore ouverts, et garde l'ancienne
méthode. Le pire cas restant : un fichier modifié mais encore ouvert, vu « inchangé » au
démarrage ; le watcher le relira à sa prochaine notification.

**Effet** : passe sans changement **3,6 s → 0,5 s** (20 003 fichiers). Sur la doc Rust
(65 910 fichiers), 0,9 à 1,4 s selon les passages, dominés par le parcours lui-même ; il
n'y a pas de mesure de départ sur ce corpus (les deux passes mesurées utilisaient déjà la
liste du dossier).

---

## 7. Extraction en parallèle

### 7.1 Le choix : paralléliser l'extraction, pas l'analyse

L'index en mémoire n'a qu'un propriétaire : le paralléliser demanderait de fusionner
plusieurs vocabulaires, ou de verrouiller. L'extraction, elle, est indépendante d'un
fichier à l'autre (lecture du disque, décodage PDF/ZIP/XML). On parallélise donc
**l'extraction seule**, pendant que le thread appelant analyse :

```text
 thread appelant                        threads d'extraction (N)
 parcours ─► taille/date ─► Job ──────► lecture + extraction
                                             │
 analyse + lot ◄─ remis dans l'ordre ◄─ Done ┘
```

### 7.2 Les structures (`core/src/sync.rs`)

```rust
struct Job  { seq: u64, path: PathBuf, stamp: FileStamp, was_indexed: bool, had_failed: bool }
struct Done { job: Job, result: Result<Extracted, ExtractError>, took: Duration }

enum Pipeline<'scope> { Inline, Pool(Pool<'scope>) }
struct Pool<'scope> {
    jobs: Option<SyncSender<Job>>,      // canal borné vers les threads
    done: Receiver<Done>,               // résultats, dans le désordre
    pending: BTreeMap<u64, Done>,       // arrivés en avance, en attente de leur tour
    next: u64,                          // prochain rang à traiter
    in_flight: usize, in_flight_bytes: u64,
    …
}
```

- `Pass::file` décide (comme avant) si un fichier doit être lu, et renvoie un `Job`.
  `Pass::complete` fait (comme avant) ce qui suit l'extraction : ajout au lot, échec noté,
  suppression. Rien d'autre n'a changé dans la logique de réconciliation.
- **L'ordre** : chaque `Job` reçoit un rang. Les résultats arrivent dans le désordre et
  attendent dans `pending` que leur tour vienne. Les documents entrent donc dans l'index
  **dans l'ordre du parcours** : mêmes identifiants, mêmes segments. Un test le vérifie
  **octet pour octet** (1, 2 et 4 threads, avec trois budgets mémoire, dont un qui force un
  segment par fichier).
- **La mémoire reste bornée** : au plus `2 × N` fichiers sont en cours (lus, pas encore
  analysés), et leur taille cumulée ne dépasse pas la moitié du budget mémoire, sauf s'il
  n'y en a qu'un (un fichier de 50 Mo doit pouvoir passer). Un fichier « en cours » le
  reste jusqu'à ce qu'il soit **traité dans l'ordre**, pas seulement reçu : sans cela, un
  gros PDF lent laisserait s'accumuler derrière lui des centaines de petits fichiers.
- **L'interruption** (`BuildOptions::cancel`) arrête l'envoi ; les fichiers déjà envoyés
  sont lus jusqu'au bout (au plus `2 × N`), puis tout se passe comme avant.
- **`std::thread::scope`** : les threads empruntent les options sans `Arc`, et ne peuvent
  pas survivre à la passe. Une erreur referme le canal, les threads s'arrêtent d'eux-mêmes.
- **Une panique dans un extracteur** (une bibliothèque de lecture de format, un fichier
  piégé) tuerait un thread sans rendre de résultat ; la passe attendrait ce résultat pour
  toujours, et l'application resterait « en cours d'indexation ». L'extraction est donc
  protégée par `catch_unwind` (`without_panic`) : le fichier est noté illisible, puis
  ignoré, comme toute autre erreur.

### 7.3 Combien de threads, et à quelle priorité

- **`BuildOptions::threads`**, par défaut un quart des cœurs logiques, entre 1 et 4
  (`default_threads`) : 1 sur un portable de 4 cœurs, 3 sur 12. L'outil doit rester
  discret. Le CLI accepte `--threads N`.
- **Avec l'OCR : 1 thread.** Tesseract occupe déjà tout un cœur par image, et l'objet
  `Ocr` n'est pas partageable entre threads (ses statistiques sont dans une `Cell`).
- **`BuildOptions::background`** : un thread Windows n'hérite pas de la priorité de celui
  qui le crée. Dans l'application, le thread d'indexation est en mode arrière-plan
  (jalon 6) ; ses threads d'extraction s'y mettent aussi. Le CLI, lui, baisse la priorité
  de tout le processus, ce qui vaut pour tous ses threads.

### 7.4 Effet (corpus synthétique, à chaud, deux lancements alternés)

| variante | total | extraction (somme) | analyse | attente |
|---|---|---|---|---|
| départ (jalon 6) | 121 s | 23,1 s | 81,6 s | — |
| analyse optimisée, 1 thread | 50,9 s | 14,9 s | 24,0 s | — |
| analyse optimisée, 3 threads | **39,0 s** | 15,6 s | 22,3 s | 4,4 s |

Avec 3 threads, le thread d'analyse n'attend plus que 4,4 s : **c'est maintenant l'analyse
qui limite**. La paralléliser à son tour est noté pour plus tard (section 12).

---

## 8. Mémoire : postings lus à la demande

### 8.1 Le constat

Jusqu'au jalon 6, ouvrir un segment le **lisait en entier** en mémoire (`Vec<u8>`), et
l'application le gardait tant qu'elle tournait. Or les postings (documents et positions
de chaque terme) font plus de 90 % du fichier, et une requête n'en lit que quelques-uns.

### 8.2 La structure (`core/src/store/segment.rs`)

```rust
enum Storage {
    Memory(Vec<u8>),   // tout le fichier (tests, segments reçus en octets)
    File(File),        // le fichier ouvert : postings lus à la demande
}

pub struct Segment {
    storage: Storage,
    layout: Layout,          // positions des 4 sections
    terms: Vec<u8>,          // vocabulaire (table de chaînes) : en mémoire
    unaccented: Vec<u8>,     // clés sans accents : en mémoire
    docs: Vec<DocMeta>,      // table des documents, décodée : en mémoire
    …
}

pub struct TermPostings<'a> {
    doc_freq: usize,
    data: Cow<'a, [u8]>,     // empruntée (Memory) ou lue dans le fichier (File)
    docs: Range<usize>,      // la partie « documents » ; les positions suivent
}
```

- `Segment::postings_of` lit les postings d'un terme **en une seule lecture positionnée**
  (`seek_read`, qui ne déplace aucun curseur partagé : plusieurs threads peuvent chercher
  en même temps dans le même fichier). Windows garde en cache les pages lues : une requête
  répétée ne touche pas le disque.
- **Tout reste vérifié à l'ouverture**, CRC des postings compris : ils sont lus par blocs
  de 1 Mo et passés à un CRC incrémental (`Crc32::update`), sans être gardés. Les
  décodeurs restent bornés (lecture vérifiée) : un fichier modifié après l'ouverture
  donne une erreur, jamais une panique.
- **Partage avec suppression.** Un instantané garde maintenant ses fichiers **ouverts**.
  Pour que l'écrivain puisse toujours supprimer un segment remplacé (fusion, ménage), le
  fichier est ouvert avec `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`
  (`OpenOptionsExt::share_mode`, sans code `unsafe`). Un nouveau test garde un ancien
  instantané, fusionne tout, vérifie que les anciens fichiers ont disparu du dossier… et
  que l'ancien instantané cherche toujours, avec son ancien contenu.
- L'écrivain **relit** le segment qu'il vient d'écrire (au lieu de garder ses octets) :
  ses instantanés sont aussi légers que ceux d'un lecteur, et ce qui a vraiment été écrit
  est vérifié.

### 8.3 Effet

| index | avant | après |
|---|---|---|
| corpus synthétique (101,7 Mo, 19 226 docs) | 131 Mo | **30 Mo** |
| doc Rust (167,7 Mo, 65 528 docs) | (≈ 200 Mo, non mesuré) | **42 Mo** |

Ce qui reste en mémoire : la table des documents décodée (chemins, débuts de ligne ou de
page de chaque document), le vocabulaire et les clés sans accents. Les temps de recherche
n'ont pas bougé (quelques microsecondes de plus par terme pour la lecture). L'ouverture
prend toujours 250 à 400 ms, puisque le CRC relit tout le fichier (voir section 12).

**Application** (`indexfiles-app --hidden`, index synthétique copié dans un dossier de
données temporaire, après sa passe de démarrage) : **60 Mo** de working set, 38,5 Mo de
mémoire privée pour le processus de l'application. WebView2, le moteur d'affichage de
Microsoft, ajoute **329 Mo** répartis sur 6 processus : c'est le gros de la mémoire de
l'application, et il ne dépend pas de notre code.

### 8.4 Segment écrit section par section

Écrire un segment le copiait d'abord, d'un seul tenant, dans un tampon (`assemble`) :
pour une fusion de 100 Mo, 100 Mo de plus au pic. `segment::Encoded` garde l'en-tête, les
4 sections et le pied séparés, et `write_to` les écrit l'un après l'autre. Pic de
l'indexation : **304 → 248 Mo** (400 Mo au départ du jalon). Le reste du pic vient de la
fusion, qui construit encore les postings du segment fusionné en mémoire.

---

## 9. Recherche : seuls les meilleurs sont triés

### 9.1 `search_top`

L'application n'affiche que 50 résultats, le CLI ceux de `--limit` ; mais `search`
triait **et localisait** (page, ligne) tous les documents trouvés.

```rust
pub fn search_top(index: &impl IndexRead, input: &str, limit: usize) -> Result<SearchOutcome, SearchError>;
pub struct SearchOutcome { pub hits: Vec<Hit>, pub total: usize, … }   // `total` : nouveau
```

1. tous les documents trouvés sont **notés** (BM25) : il le faut pour savoir lesquels sont
   les meilleurs ;
2. le **seuil**, c'est-à-dire le `limit`-ième meilleur score, est trouvé en temps linéaire
   (`select_nth_unstable_by`) sur les **seuls scores** : aucune comparaison de chemins ;
3. seuls les documents qui atteignent le seuil sont gardés, puis **triés** par (score
   décroissant, chemin) et coupés à `limit` ;
4. seuls ceux-là sont **localisés**.

Pourquoi un seuil, et pas une sélection directe sur (score, chemin) ? Une première version
le faisait, et la négation seule (`-cours`, tous les scores à 0) est passée de 2,8 à
5,4 ms. À score égal, l'ordre est celui des chemins, que l'on compare composant par
composant, ce qui est coûteux. Le tri de la bibliothèque standard repère les séries déjà
triées, et les documents arrivent dans l'ordre de leurs identifiants, qui est presque
celui des chemins (ordre du parcours). La sélection, elle, ne profite pas de cet ordre.
Avec le seuil, on ne trie que les candidats, en gardant cet avantage.

`search` est devenu `search_top(index, requête, usize::MAX)`. Un test vérifie que
`search_top(k)` rend **exactement** les k premiers de `search`, pour tous les k, avec le
même total, les mêmes corrections et les mêmes scores.

### 9.2 Vocabulaire mis à plat pour la recherche approchée

Sur la doc Rust, la recherche approchée prenait 20 à 22 ms. Le banc a mesuré le simple
**parcours** du vocabulaire, sans rien comparer : **24 ms**. L'automate de Levenshtein ne
coûtait presque rien ; tout le temps passait à décoder les tables (clés compressées par
préfixes) et à fusionner celles des deux segments, terme par terme.

```rust
struct Vocabulary {
    text: String,        // tous les termes vivants, bout à bout, dans l'ordre alphabétique
    ends: Vec<u32>,      // fin de chaque terme dans `text`
    ids: Vec<TermId>,    // identifiants (un par segment qui contient le terme)
    id_ends: Vec<u32>,   // fin des identifiants de chaque terme
}
// dans DiskIndex :
vocabulary: OnceLock<Result<Vocabulary, String>>,
```

Un instantané ne change jamais : il construit son `Vocabulary` à la **première** recherche
approchée, puis le parcourt directement. L'ordre est le même qu'avant (alphabétique), donc
l'automate garde sa réutilisation des préfixes communs.

| doc Rust, 197 657 termes | avant | après |
|---|---|---|
| parcours du vocabulaire | 24 ms | **0,36 ms** |
| construction (une fois par instantané) | — | 19 ms, **4,6 Mo** |
| `itertor`, `implementaion`, `borrow~` | 20–22 ms | **4,0–5,4 ms** |

Coût : une recherche approchée sur deux instantanés différents (après une validation du
watcher) reconstruit la table. C'est le prix d'une recherche approchée d'avant, une fois.

---

## 10. Chemins de plus de 260 caractères

La limite historique de Windows (`MAX_PATH`, 260 caractères) ne s'applique pas aux appels
de la bibliothèque standard de Rust, qui ajoute d'elle-même le préfixe `\\?\` aux chemins
longs. Un nouveau test d'intégration (`core/tests/long_paths.rs`) vérifie toute la
chaîne sur des chemins de plus de 300 caractères : parcours, extraction (texte et DOCX),
recherche, chemin rechargé depuis le disque, extraits, modification, suppression.

**Un bug trouvé** : le watcher ouvre le dossier indexé par un appel direct à
`CreateFileW` (`watch/win32.rs`), sans le préfixe. Un dossier indexé dont le chemin
dépasse 260 caractères ne pouvait pas être surveillé. Corrigé : le chemin est rendu absolu
(`std::path::absolute`, qui retire `.`, `..` et les `/`, car un chemin verbatim n'est plus
normalisé par Windows), puis préfixé : `\\?\C:\…`, ou `\\?\UNC\serveur\…` pour un partage
réseau. Testé.

**Non vérifié** : l'ouverture d'un tel fichier depuis l'application (`explorer.exe`, qui a
ses propres limites). Il faudrait cliquer dans la fenêtre, ce que l'on ne fait pas sur
l'écran de l'auteur.

---

## 11. Résultats finaux

### 11.1 Indexation

| corpus | passe | durée | remarque |
|---|---|---|---|
| synthétique, 20 003 fichiers | première indexation, à chaud | **39 s** | 121 s au départ |
| | première indexation, à froid | 300 à 425 s | limitée par l'antivirus |
| | passe sans changement | **0,5 s** | 3,6 s au départ |
| doc Rust, 65 910 fichiers | première indexation | 24 min | à froid, deux fois : antivirus |
| | passe sans changement | **0,9 à 1,4 s** | pas de mesure de départ |

Pic de mémoire de l'indexation : **248 Mo** (synthétique, 400 Mo au départ) et **258 Mo**
(doc Rust ; 516 Mo avec la lecture complète des segments en mémoire).

### 11.2 Recherche, corpus synthétique (19 226 documents)

Médianes sur 20 exécutions. « Avant » : `search`, tous les résultats triés (jalon 6) ;
« après » : `search_top(50)`, ce que fait l'application.

| type | requête | résultats | avant | après |
|---|---|---|---|---|
| mot rare | `zygomorphe` | 3 | 6 µs | 10 µs |
| mot peu fréquent | `pythagore` | 79 | 11 µs | 16 µs |
| mot fréquent | `fourier` | 869 | 75 µs | 47 µs |
| mot très fréquent | `cours` | 9 833 | 3,3 ms | **0,47 ms** |
| ET (2 fréquents) | `cours chapitre` | 5 259 | 1,9 ms | 0,78 ms |
| ET (fréquent + rare) | `cours pythagore` | 71 | 394 µs | 397 µs |
| ET (3 mots) | `cours chapitre exercice` | 2 905 | 1,4 ms | 0,92 ms |
| OU | `fourier OR laplace` | 1 283 | 161 µs | 88 µs |
| négation | `fourier -laplace` | 721 | 86 µs | 58 µs |
| négation seule | `-cours` | 9 393 | 2,8 ms | 2,2 ms |
| sans accents | `diagonalisee` | 782 | 63 µs | 38 µs |
| phrase | `"transformée de Fourier"` | 840 | 365 µs | 256 µs |
| phrase (anglais) | `"binary search tree"` | 268 | 247 µs | 228 µs |
| faute de frappe | `fourrier` | 1 768 | 173 µs | 68 µs |
| faute de frappe (long) | `eigenvaleu` | 202 | 1,7 ms | 0,80 ms |
| approché forcé | `laplace~` | 562 | 2,2 ms | 1,2 ms |

Les mots rares prennent quelques microsecondes de plus : leurs postings sont lus dans le
fichier au lieu d'être déjà en mémoire.

### 11.3 Recherche, doc Rust (65 528 documents, 197 657 termes)

| type | requête | résultats | tout trier | après |
|---|---|---|---|---|
| mot rare | `zeroable` | 5 | 15 µs | 15 µs |
| mot fréquent | `iterator` | 1 794 | 2,3 ms | 1,8 ms |
| mot très fréquent | `function` | 37 317 | 59,8 ms | **2,0 ms** |
| ET | `vec push` | 362 | 0,8 ms | 0,5 ms |
| OU | `struct OR enum` | 33 469 | 56,9 ms | **5,6 ms** |
| négation seule | `-iterator` | 63 734 | 23,5 ms | 22,8 ms |
| phrase | `"mutable reference"` | 504 | 2,1 ms | 2,0 ms |
| phrase longue | `"returns an iterator over the"` | 502 | 7,3 ms | 8,7 ms |
| faute de frappe | `itertor` | 23 | 20,8 ms (avant §9.2) | **4,0 ms** |
| approché forcé | `borrow~` | 2 233 | 24,9 ms (avant §9.2) | **5,4 ms** |

### 11.4 Extraits

8 extraits (les 8 premiers résultats, en un seul appel, comme l'application) : de 2 à
24 ms sur la doc Rust, de 1 à 10 ms sur le corpus synthétique. L'extrait d'un mot de la
dernière page d'un PDF de 400 pages (le pire cas : tout le document est relu) prend
**56 ms**.

---

## 12. Ce qui reste lent, et les pistes

> Jalon 8 : l'analyse en parallèle, la négation seule, l'ouverture et la fusion au fil de
> l'eau ont été traitées ; voir [`jalon8.md`](jalon8.md).

| point | mesure | piste |
|---|---|---|
| première indexation à froid | 24 min pour 66 000 fichiers | limite du disque et de l'antivirus ; rien à gagner dans le code |
| analyse sur un seul thread | 22 s sur 39 s | analyser en parallèle (un vocabulaire par thread, fusionnés à l'écriture du segment) |
| négation seule, beaucoup de résultats | 23 ms pour 63 734 documents | rang de chaque chemin calculé une fois par instantané, pour comparer des entiers |
| ouverture de l'index | 250 à 400 ms | le CRC relit tout le fichier ; on pourrait vérifier les postings en arrière-plan |
| pic de l'indexation | ~250 Mo | la fusion construit les postings du nouveau segment en mémoire ; les écrire au fil de l'eau |
| WebView2 | 329 Mo | hors de notre code |
| extrait d'un gros PDF | 56 ms (400 pages) | n'extraire que la page voulue (noté au jalon 6) |
| phrase avec mots vides | 8,7 ms sur la doc Rust | les positions de chaque terme sont toutes décodées |

---

## 13. Tests ajoutés

| test | ce qu'il vérifie |
|---|---|
| `extraction_parallele_identique_a_la_sequentielle` | segments identiques octet pour octet avec 1, 2 et 4 threads, trois budgets mémoire |
| `ancien_instantane_apres_suppression_de_ses_segments` | un instantané cherche encore après la suppression de ses fichiers par une fusion |
| `meilleurs_resultats_identiques_au_debut_du_classement` | `search_top(k)` = les k premiers de `search`, pour tous les k |
| `assert_same_as_fresh` (tests du jalon 5, complétés) | sur l'index disque à plusieurs segments, `search_top(1..3)` = début du classement complet |
| `sync::panique_d_un_extracteur_devient_un_echec` | une panique d'extracteur devient un fichier illisible |
| `long_paths::indexation_recherche_extraits_et_mises_a_jour` | chemins de plus de 300 caractères, de bout en bout |
| `long_paths::watcher_sur_un_dossier_au_chemin_long` | watcher sur un dossier indexé au chemin long (échouait avant le correctif) |
| `hash::deterministe_et_discriminant`, `crc32::par_morceaux` | FxHash, CRC incrémental |
| `bench::formats::*` | PDF, DOCX, PPTX générés, relus par le moteur |

Les tests existants comparaient déjà l'index sur disque à un index reconstruit de zéro
(mêmes résultats, mêmes scores au bit près) : ils couvrent le cache de mots, la date de
la liste du dossier, l'extraction parallèle (3 threads par défaut) et le vocabulaire mis à
plat. **218 tests** au total.

---

## 14. Comment refaire les mesures

```powershell
# 1. Le banc (optimisé)
cargo build --release -p indexfiles-bench

# 2. Le corpus synthétique (dans target/, ignoré par git ; ~480 Mo, ~2 min)
target\release\indexfiles-bench corpus target\bench\synth --files 20000

# 3. Indexation (lancer deux fois : la première est souvent ralentie par l'antivirus)
target\release\indexfiles-bench index target\bench\synth --index-dir target\bench\idx-synth --touch 100
target\release\indexfiles-bench index target\bench\synth --index-dir target\bench\idx-synth --threads 1 --no-rebuild

# 4. Profil de l'extraction par type
target\release\indexfiles-bench extract target\bench\synth --every 4

# 5. Recherche, extraits, mémoire
target\release\indexfiles-bench search --index-dir target\bench\idx-synth --suite synth

# 6. Corpus réel : la doc de Rust (24 min la première fois)
target\release\indexfiles-bench index "D:\Rust\rustup\toolchains\stable-x86_64-pc-windows-msvc\share\doc\rust\html" --index-dir target\bench\idx-rust --no-rebuild
target\release\indexfiles-bench search --index-dir target\bench\idx-rust --suite rust
```

Avec le CLI : `indexfiles index <dossier> --threads N` règle le nombre de threads
d'extraction ; `indexfiles search … --limit N` ne trie et ne localise plus que les N
premiers.
