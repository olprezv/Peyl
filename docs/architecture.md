# Architecture

Statut : **jalons 1 à 13 réalisés** (jalon 12 : application installable, [`jalon12.md`](jalon12.md) ; jalon 13 : refonte de l'interface, [`jalon13.md`](jalon13.md)). L'application (jalon 6) est expliquée dans
[`jalon6.md`](jalon6.md), les mesures et optimisations dans [`jalon7.md`](jalon7.md),
[`jalon8.md`](jalon8.md) et [`jalon9.md`](jalon9.md), l'explorateur de fichiers dans
[`jalon10.md`](jalon10.md), sa deuxième passe dans [`jalon11.md`](jalon11.md). Les sections 1 à 6 décrivent le code tel qu'il est,
et les écarts avec la proposition initiale sont listés en section 9. Le format sur disque
est détaillé octet par octet, avec un exemple réel, dans [`jalon2.md`](jalon2.md) (les
segments) et [`jalon5.md`](jalon5.md) (le manifeste v2, l'écriture incrémentale).

---

## 1. Découpage en crates et modules

```
IndexFiles/
├── Cargo.toml                  workspace
├── crates/
│   ├── core/  (indexfiles-core, bibliothèque, tout le moteur)
│   │   └── src/
│   │       ├── lib.rs          build_index : parcours + extraction + indexation
│   │       ├── browse.rs       explorateur : listing, tri naturel, renommage, Corbeille,
│   │       │                   lecteurs, état d'index des fichiers (jalon 10)
│   │       ├── transfer.rs     copier, déplacer sans écraser ni perdre (jalon 11)
│   │       ├── icons.rs        icônes et noms de types de Windows (jalon 11)
│   │       ├── png.rs          encodeur PNG écrit de zéro (jalon 11)
│   │       ├── launch.rs       ouvrir à la bonne page ou ligne (jalon 11)
│   │       ├── location.rs     Location, LocationMap (position → page/ligne)
│   │       ├── hash.rs         FxHash écrit de zéro, pour les tables de l'analyse (jalon 7)
│   │       ├── extract/        lecture des formats → texte + localisation
│   │       │   ├── mod.rs      Extracted, choix selon l'extension, taille max
│   │       │   ├── text.rs     TXT, Markdown, code (BOM, CRLF, UTF-16, Windows-1252)
│   │       │   ├── pdf.rs      PDF page par page (crate lopdf), pages scannées → OCR
│   │       │   ├── zip.rs      lecteur ZIP écrit de zéro (jalon 4)
│   │       │   ├── xml.rs      lecteur XML minimal écrit de zéro, sans DTD (jalon 4)
│   │       │   ├── office.rs   DOCX (paragraphes), PPTX (diapositives) (jalon 4)
│   │       │   └── ocr.rs      tesseract.exe en sous-processus, cache (jalon 4)
│   │       ├── analysis/       ÉCRIT DE ZÉRO
│   │       │   ├── tokenizer.rs   découpage en tokens + positions
│   │       │   ├── normalize.rs   minuscules + suppression des accents
│   │       │   ├── stopwords.rs   listes FR et EN
│   │       │   ├── stem/          racinisation FR et EN (Snowball, traduit à la main)
│   │       │   └── mod.rs         pipeline complet, détection de langue
│   │       ├── index/          ÉCRIT DE ZÉRO
│   │       │   ├── mod.rs         Posting, DocMeta, FileStamp, trait IndexRead
│   │       │   ├── analyzed.rs    Analyzer, AnalyzedDoc : analyse d'un document, par thread (jalon 8)
│   │       │   ├── strmap.rs      table chaîne → valeur compacte, cache de l'analyseur (jalon 9)
│   │       │   └── memory.rs      InMemoryIndex : ajout des documents analysés
│   │       ├── query/          ÉCRIT DE ZÉRO
│   │       │   ├── parser.rs      requête texte → AST (mots, mot~, "phrases")
│   │       │   ├── plan.rs        résolution des feuilles : termes, phrases, mots approchés
│   │       │   ├── boolean.rs     évaluation par fusion de listes triées
│   │       │   ├── rank.rs        classement BM25 et localisation (jalon 3)
│   │       │   ├── fuzzy.rs       automate de Levenshtein sur le vocabulaire (jalon 3)
│   │       │   ├── names.rs       recherche par nom de fichier (jalon 10)
│   │       │   ├── filter.rs      filtres type: et modifié: (jalon 11)
│   │       │   └── mod.rs         search(), search_top_in() (dossier, jalon 10), highlights()
│   │       ├── snippet.rs      extraits : relire, redécouper, surligner (jalon 6)
│   │       ├── store/          ÉCRIT DE ZÉRO (jalon 2)
│   │       │   ├── varint.rs      entiers à longueur variable, lecture bornée
│   │       │   ├── crc32.rs       somme de contrôle (slicing-by-16, jalon 8)
│   │       │   ├── strtable.rs    table de chaînes triées, préfixes partagés, blocs
│   │       │   ├── segment.rs     format du segment ; postings lus à la demande (jalon 7),
│   │       │   │                  écrits au fil de l'eau (jalon 8)
│   │       │   ├── manifest.rs    MANIFEST v2 : segments, suppressions, échecs (jalon 5)
│   │       │   ├── reader.rs      DiskIndex : plusieurs segments lus comme un seul (jalon 5)
│   │       │   ├── writer.rs      Index : écrivain unique, validations, instantanés (jalon 5)
│   │       │   ├── merge.rs       fusion de segments, politique par niveaux (jalon 5)
│   │       │   └── mod.rs         erreurs, enregistrement complet, ménage
│   │       ├── sync.rs         réconciliation disque ↔ index, incrémentale, interruptible,
│   │       │                   extraction (jalon 7) et analyse (jalon 8) en parallèle
│   │       ├── watch/          surveillance des dossiers (jalon 5)
│   │       │   ├── mod.rs      watcher, regroupement des rafales, boucle watch::run
│   │       │   └── win32.rs    FFI Windows écrite à la main (seul code unsafe)
│   │       └── walk.rs         parcours des dossiers, exclusions, casse réelle
│   │   └── tests/              intégration : corpus, Snowball, robustesse, stockage,
│   │                           incrémental et watcher (jalon 5)
│   ├── cli/   (indexfiles-cli, binaire `indexfiles` : arguments, affichage)
│   ├── bench/ (indexfiles-bench : corpus synthétique, mesures, jalon 7)
│   └── app/   (indexfiles-app, application Tauri, jalon 6)
│       ├── src/engine.rs       moteur sans Tauri : écrivain, lecture seule, extraits
│       ├── src/explorer.rs     explorateur sans Tauri : listing, aperçu, surveillance (jalon 10),
│       │                       icônes, arbre, file de transferts (jalon 11)
│       ├── src/settings.rs     réglages JSON
│       ├── src/shell.rs        ouvrir, montrer dans l'Explorateur
│       ├── src/main.rs         fenêtres (recherche, explorateur), raccourci, notification, commandes
│       └── tauri.conf.json     fenêtre, CSP, arguments de WebView2
├── ui/                         interface Vue 3 + TypeScript (Vite, sans serveur) ;
│                               ui/src/explorer/ : la fenêtre explorateur (jalon 10) ;
│                               ui/src/style.css : jetons de couleur et polices (jalon 13)
├── tools/apercu-ui/            rendu hors écran de l'interface (Chrome headless, faux
│                               pont Tauri, données inventées ; jamais livré, jalon 13)
├── tests/fixtures/             corpus versionné + listes de référence Snowball
└── docs/
```

**Pourquoi un workspace avec une bibliothèque et un CLI ?** Au jalon 6, Tauri appelle
`indexfiles-core` directement, sans passer par un sous-processus. Le CLI ne contient que
le parsing des arguments et l'affichage, donc tout ce qui est testable vit dans `core`.

**Dépendances prévues au jalon 1** (aucune ne touche à l'indexation) :

- `lopdf` : lecture PDF en pur Rust. `extract_text(&[n])` donne le texte de la page `n`,
  ce qui fournit la localisation par page. Elle ne demande ni DLL ni compilateur C.
- `encoding_rs` : décodage Windows-1252 et UTF-16 des vieux fichiers texte.
- `walkdir` : parcours récursif des dossiers.
- `clap` : arguments du CLI.

Sans dépendance : tokenisation, accents, stop words, index, parseur de requêtes.

---

## 2. Extraction : du fichier au texte localisé

L'extracteur ne connaît rien à l'index. Il produit **un seul `String`** et la liste des
débuts d'unité (page ou ligne). C'est plus économe que le `String` par ligne prévu au
départ : un fichier de 100 000 lignes ne fait qu'une allocation.

```rust
enum UnitKind { Page, Line, Paragraph, Slide }   // Paragraph et Slide : jalon 4

struct Extracted {
    kind: UnitKind,
    text: String,
    unit_starts: Vec<usize>,          // décalage en octets du début de chaque unité
}

fn extract_file(path: &Path, max_bytes: u64) -> Result<Extracted, ExtractError>;
```

- **TXT, Markdown, code** : on lit les octets puis on choisit l'encodage dans cet ordre :
  BOM UTF-8 (retiré), BOM UTF-16 LE/BE, UTF-8 valide, sinon Windows-1252 en repli. Le
  repli ne peut pas échouer. Un octet nul dans les 8 premiers Ko signale un binaire
  déguisé, qui est refusé. Une unité par ligne ; le `\r` de `\r\n` est un simple
  séparateur. Au jalon 1, le Markdown est traité comme du texte brut : `#`, `*` et `` ` ``
  deviennent de simples séparateurs.
- **PDF** : une unité par page. Si une page échoue (police exotique, flux corrompu), elle
  reste vide et les autres sont indexées. Un PDF scanné donne des pages vides, que l'OCR
  traitera au jalon 4.
- **Garde-fous** : taille maximale par fichier (50 Mo, réglable), bornée aussi pendant la
  lecture. Une erreur est notée dans le bilan, puis le fichier est ignoré.

---

## 3. Analyse : du texte aux termes (écrit de zéro)

La même analyse sert à l'indexation **et** aux requêtes. C'est la condition pour qu'un
mot de la requête retrouve le même mot dans le document. Le pipeline, pour chaque token :

```
texte ─► tokenizer ─► minuscules ─► stop word ? ─► racinisation ─► suppression des accents ─► terme
                         │              │ oui : position consommée, terme non émis
                         └ position n
```

1. **Tokenizer** : un token est une suite maximale de caractères alphanumériques Unicode.
   Tout le reste sépare : espaces, ponctuation, `_`, `-`, `'`, `’`.
   - `l'algorithme` donne `l` et `algorithme` ; `l` est ensuite retiré comme stop word.
   - `calculer_moyenne` donne `calculer` et `moyenne`, utile pour le code. Le découpage
     camelCase est reporté à plus tard.
   - Les nombres sont gardés : `2024` est un terme.
   - Un token de plus de 64 caractères (hash, base64) est ignoré.
2. **Minuscules** : `char::to_lowercase`, compatible Unicode, plus la recomposition des
   accents décomposés (`e` + U+0301 → `é`, fréquent dans les fichiers venant de macOS).
3. **Stop words** : listes FR (~105 mots) et EN (~75 mots), prudentes : « été » et
   « plus » n'y sont pas. Une seule liste combinée sert à l'index et aux requêtes. Elle est
   testée **avant** la racinisation, sur la forme accentuée.
4. **Racinisation** : algorithmes Snowball français et anglais (Porter2), traduits à la
   main depuis `french.sbl` et `english.sbl`, et validés contre les listes de référence
   officielles (21 653 mots FR et 42 649 mots EN, conformes à 100 %).
   - **Langue choisie par document** : on compte, sur les 2 000 premiers tokens, les mots
     vides propres à chaque langue. Le français l'emporte en cas d'égalité.
   - **Requête** : un ou deux mots ne suffisent pas à deviner une langue. Chaque mot est
     donc racinisé dans les deux langues, et l'on cherche l'une **ou** l'autre racine.
   - Exemples : `calculer`, `calculé`, `calcule` et `calcul` donnent tous `calcul`.
     Limite connue, voulue par Snowball : `-ons` n'est pas retiré (`calculons` donne
     `calculon`), car le retirer fait plus de dégâts que de bien.
5. **Suppression des accents en dernier** : le stemmer français a besoin des accents
   (`é`, `è`, `ê` changent les règles), donc on les retire après. Une table écrite à la
   main couvre le latin étendu : `é` → `e`, `œ` → `oe`, `ß` → `ss`, `ç` → `c`, etc.

**Requêtes sans accents.** Comme on racinise *avant* de retirer les accents, un mot tapé
sans accents ne donne pas toujours la même racine : `données` donne `don`, mais `donnee`
donne `donne`, car le raciniseur ne reconnaît `-ées` qu'avec l'accent. L'index garde donc
aussi une **table des clés sans accents**. La clé d'un mot est la racine de sa forme sans
accents : à l'indexation, `données` → `donnees` → clé `donne` → terme `don`. La requête
`donnee` calcule la même clé (`donne`) et retrouve le terme, quelle que soit la flexion :
`donnee`, `donnees`, `derivees` fonctionnent.

**Positions.** Chaque token reçoit un numéro de position `0, 1, 2…` dans le document,
**y compris les stop words**, qui consomment une position sans être indexés. Dans
« théorème de Pythagore », `théorème` est à la position 0 et `pythagore` à la position 2.
Au jalon 3, la phrase exacte vérifiera le même écart de 2, et « théorème Pythagore » ne
sera pas confondu avec la phrase.

---

## 4. Index inversé en mémoire (jalon 1)

```rust
type DocId  = u32;   // indice dans DocTable, dense : 0, 1, 2…
type TermId = u32;

struct Posting {
    doc: DocId,
    positions: Vec<u32>,  // triées ; la fréquence tf vaut positions.len()
}

struct PostingList(Vec<Posting>);   // triée par DocId croissant, sans doublon

struct DocMeta {
    path: PathBuf,
    language: Language,        // langue détectée (choix du raciniseur)
    token_count: u32,          // longueur du document, mots vides compris (BM25)
    locations: LocationMap,
}

// Passage d'une position à sa page ou sa ligne. On ne stocke que la position du premier
// token de chaque unité : [0, 412, 980] → la page 2 commence à la position 412.
// On cherche l'unité de la position p par recherche dichotomique.
struct LocationMap { kind: UnitKind, starts: Vec<u32> }

struct InMemoryIndex {
    vocab: HashMap<String, TermId>,          // terme → identifiant
    unaccented: HashMap<String, Vec<TermId>>, // clé sans accents → termes (section 3)
    postings: Vec<Vec<Posting>>,             // indexé par TermId, trié par DocId
    docs: Vec<DocMeta>,                      // indexé par DocId
}
```

**Pourquoi ces choix ?**

- **Des `DocId` denses et croissants.** Les documents sont ajoutés dans l'ordre, donc
  chaque posting list est triée **sans tri explicite**. Une liste triée permet les
  opérations booléennes par fusion en O(n + m). C'est aussi ce qui permettra la
  compression delta au jalon 2 : on stocke des écarts entre identifiants, qui sont de
  petits nombres.
- **Les positions et `token_count` dès le jalon 1**, alors que la recherche booléenne n'en
  a pas besoin. Les ajouter plus tard obligerait à réécrire la construction de l'index.
  Le coût mémoire est assumé pour l'instant ; c'est le format disque qui le réduira.
- **La `LocationMap` creuse** : un `u32` par page ou par ligne, au lieu d'une entrée par
  token. Une ligne vide a le même début que la suivante, ce que la dichotomie gère.
- **Une `HashMap` pour le vocabulaire en mémoire** : c'est l'accès le plus simple. Sur
  disque, il deviendra une liste triée (section 6), indispensable à l'automate de
  Levenshtein du jalon 3, qui parcourt le vocabulaire dans l'ordre.

---

## 5. Recherche booléenne (jalon 1)

**Syntaxe** (le ET est implicite, comme dans un moteur web) :

| Requête                         | Sens                                     |
|---------------------------------|------------------------------------------|
| `fourier transformée`           | les deux mots (ET implicite)             |
| `fourier AND transformée`       | idem, explicite                          |
| `fourier OR laplace`            | l'un ou l'autre                          |
| `fourier NOT discrète`, `-discrète` | le premier sans le second            |
| `(fourier OR laplace) signal`   | parenthèses                              |

Précédence, de la plus forte à la plus faible : `NOT`, puis `AND`, puis `OR`. Les
opérateurs ne sont reconnus qu'en MAJUSCULES : « and » en minuscules reste un mot.

```
or    := and ( "OR" and )*
and   := unary ( "AND"? unary )*
unary := ("NOT" | "-") unary | atom
atom  := MOT | "(" or ")"
```

**Évaluation** : chaque nœud de l'AST produit une liste triée de `DocId`.

- ET : intersection par fusion.
- OU : union par fusion.
- NON : différence. `a NOT b` se calcule comme `a \ b`.
- Un `NOT` seul (`-brouillon`) se calcule comme le complément par rapport à tous les
  documents.
- Chaque mot passe par l'analyse de requête (racines FR et EN, forme sans accents). Si
  c'est un stop word, il disparaît : `le AND fourier` équivaut à `fourier`. Si toute la
  requête se vide, le résultat est vide, avec un message.
- Dans un ET, les listes les plus courtes sont intersectées en premier.
- Depuis le jalon 3 : `"phrase exacte"`, `mot~` (recherche approchée forcée), et
  recherche approchée automatique pour un mot absent du vocabulaire.

**Sortie du CLI** : on liste les fichiers trouvés avec la localisation de la première
occurrence, par exemple `cours/signal.pdf  (page 3)`. Depuis le jalon 3, ils sont
**classés par pertinence (BM25)**, et `--scores` affiche le score.

### Jalon 3 : classement, phrases, fautes de frappe

Détail complet, avec exemples chiffrés, dans [`jalon3.md`](jalon3.md).

- **Plan de requête** (`plan.rs`) : chaque feuille est résolue une fois. Un token devient
  un `Group` (racines fr/en, clé sans accents, termes proches, union de leurs
  documents) ; une phrase devient `PhraseHits` (documents, nombre d'occurrences,
  première position). L'évaluation booléenne et le classement réutilisent ce travail.
- **BM25** (`rank.rs`) : `k1 = 1.2`, `b = 0.75`, idf `ln(1 + (N − df + 0.5)/(df + 0.5))`.
  Un groupe compte comme un seul terme (tf additionnés, df = taille de l'union). Les
  mots niés ne comptent pas. Tri par score décroissant, puis par chemin.
- **Phrase** : intersection des documents, puis vérification des écarts de position
  (les mots vides consomment une position) sur les seuls candidats.
- **Fautes** (`fuzzy.rs`) : distance OSA (inversion = 1), 0/1/2 selon la longueur de la
  forme comparée (mot tapé, racines) ; automate simulé ligne par ligne sur le vocabulaire
  trié, avec réutilisation des préfixes et élagage des branches mortes ; seuls les termes
  les plus proches, au plus 50, poids `1/(1 + d)`. Jamais d'office pour un mot nié, ni
  dans une phrase.
- **Trait `IndexRead`** : `tfs`, `positions_in`, `for_each_term`, `avg_doc_len`. Format
  disque inchangé.

```
indexfiles index  <dossier> [--exclude <motif>]... [-v] [--index-dir D]   # construit + enregistre
indexfiles search "<requête>" [--limit N] [--index-dir D]                # recharge + cherche
indexfiles stats  [--index-dir D]                                        # décrit l'index
```

Depuis le jalon 2, l'index est enregistré (par défaut dans
`%LOCALAPPDATA%\IndexFiles\index`) et rechargé à chaque recherche.
Exclusions par défaut : `.git`, `.hg`, `.svn`, `node_modules`, `target`, `.venv`, `venv`,
`__pycache__`, `.idea`, `.vscode`, `.gradle`, `.index`. Un motif porte sur le nom d'un
fichier ou d'un dossier, sans tenir compte de la casse : `build` (nom exact) ou `*.log`
(suffixe).

**Tests du jalon 1** (`cargo test`, 64 tests)

- Tests unitaires (53) : tokenizer (élisions, `_`, Unicode, accents décomposés, CRLF),
  minuscules et accents, stop words, détection de langue, positions, fusions de listes,
  parseur (précédence, parenthèses, erreurs), évaluation booléenne, localisation.
- Conformité Snowball : 21 653 mots FR et 42 649 mots EN, plus 50 000 mots aléatoires
  piégeux sans plantage.
- Intégration sur `tests/fixtures/corpus/` (détail dans `tests/fixtures/README.md`) : un
  PDF réel de 3 pages (la page retournée est vérifiée), UTF-8 avec BOM et CRLF,
  Windows-1252, UTF-16, Markdown, code, anglais, exclusions, fichiers illisibles, taille
  maximale.
- Robustesse : octets et requêtes aléatoires, sans plantage.

**Tests du jalon 2** (92 tests au total) : aller-retour disque identique à la mémoire,
crash simulé, chaque octet abîmé détecté, corruption masquée sans panique, recherche
pendant une réindexation. Détail dans [`jalon2.md`](jalon2.md), section 7.

**Tests du jalon 3** (115 tests au total) : automate de Levenshtein identique au calcul
naïf sur des mots aléatoires, classement BM25, phrases, fautes de frappe, scores
identiques au bit près en mémoire et sur disque. Détail dans [`jalon3.md`](jalon3.md),
section 7.

---

## 6. Format sur disque (jalon 2, réalisé)

Le principe est celui de Lucene, réimplémenté ici : des **segments immuables** et un
**manifeste remplacé d'un seul coup**. Il couvre la persistance (jalon 2) et prépare les
mises à jour incrémentales et la recherche concurrente (jalon 5).

```
%LOCALAPPDATA%\IndexFiles\index\
├── MANIFEST            génération courante + nom de son segment, CRC
└── seg_00000003.ixf    un index complet : POSTINGS · TERMS · UNACCENTED · DOCS + pied
```

- **Un seul fichier par segment**, découpé en sections avec un pied qui donne la position
  et le CRC-32 de chacune. La proposition en prévoyait quatre ; voir `jalon2.md`, 6.3.
- **Postings** : écarts de DocId et de positions en varint. Documents et positions sont
  séparés, pour que BM25 ne décode pas les positions.
- **Vocabulaire et clés sans accents** : tables de chaînes triées, avec préfixes partagés
  et blocs de 16, consultées par dichotomie. L'identifiant d'un terme sur disque est son
  rang alphabétique.
- **Documents** : chemins relatifs à la racine (UTF-8, ou UTF-16 brut pour les noms
  Windows non UTF-8), langue, débuts de page ou de ligne, taille et date du fichier.
- **Résistance aux crashs** : segment `.tmp` → `fsync` → renommage, puis `MANIFEST.tmp` →
  `fsync` → renommage par-dessus `MANIFEST`, puis ménage. La lecture ne supprime jamais
  rien : c'est l'écriture suivante qui fait le ménage.
- **Lecture** (jalon 7) : le vocabulaire, les clés sans accents et la table des documents
  sont lus en mémoire ; les postings restent sur le disque et sont lus terme par terme
  (lecture positionnée). Le fichier reste ouvert, en partage avec suppression : le ménage
  peut supprimer un segment qu'une recherche lit encore. Toujours pas de `mmap`, qui
  empêcherait sous Windows de supprimer le fichier. (Jusqu'au jalon 6 : lu en entier.)
  Le CRC des postings est toujours vérifié à l'ouverture, 16 octets à la fois depuis le
  jalon 8 (ouverture 2,8 à 3 fois plus rapide).
- **Écriture** (jalon 8) : les postings d'un nouveau segment (lot ou fusion) partent dans
  le fichier temporaire terme par terme ; seuls le vocabulaire, les clés sans accents et
  la table des documents restent en mémoire jusqu'au pied.
- **Concurrence entre processus** : si le segment disparaît pendant l'ouverture, on relit
  le manifeste ; « accès refusé » pendant un remplacement provoque un nouvel essai bref.
- **Jalon 5 (réalisé)** : plusieurs segments par manifeste, documents supprimés notés
  dans le manifeste (validés avec le segment qui les remplace), fusion en tâche de fond
  avec report des suppressions survenues pendant la fusion, instantané partagé
  `Arc<DiskIndex>` pour chercher sans verrou, écrivain unique (fichier `LOCK`),
  réconciliation incrémentale et watcher. Détail : [`jalon5.md`](jalon5.md).

---

## 7. Avis sur la stack proposée

- **Rust pour le cœur : oui.** Mémoire maîtrisée, pas de ramasse-miettes, de vrais
  threads, et le binaire se distribue seul. C'est le bon outil pour un index compact.
- **Tauri 2 : oui.** WebView2 est préinstallé sous Windows 11 et l'empreinte est d'environ
  30 Mo contre plus de 150 Mo pour Electron. Le raccourci global et la fenêtre sans bordure
  sont gérés par des plugins officiels.
- **Vue 3 : rien à redire.** Svelte serait un peu plus léger, mais l'écart ne compte pas
  pour une fenêtre de résultats. On garde Vue si tu le connais.
- **Tesseract : c'est le point faible sous Windows.** **Décidé au jalon 4 : option 1**,
  `tesseract.exe` en sous-processus, installé dans `D:\Programs\Tesseract-OCR`, et les
  PDF scannés lus par leurs images intégrées, sans pdfium (voir `jalon4.md`). Les options
  envisagées :
  1. **Appeler `tesseract.exe` en sous-processus** (installé à part ou embarqué dans
     l'application, avec les modèles `fra` et `eng`). Un plantage de l'OCR ne fait pas
     tomber l'indexeur, et on peut le lancer en priorité basse. C'est ma préférence
     actuelle.
  2. **L'OCR intégré à Windows** (`Windows.Media.Ocr`, via la crate `windows`) : local et
     sans installation, mais réservé à Windows, avec une qualité moindre sur les formules
     et les scans dégradés.
  3. Lier Tesseract en C : la meilleure intégration, mais la compilation la plus coûteuse.

  Les PDF scannés auraient pu être *rendus* en images (pdfium, en DLL) ; on lit à la
  place l'image intégrée la plus grande de chaque page.

---

## 8. Sécurité

Le moteur lit **tous** les fichiers de l'utilisateur, y compris des fichiers téléchargés.
La surface d'attaque est donc surtout la lecture des formats.

- **Code du moteur** : aucun `unsafe`, sauf dans `watch/win32.rs` (jalon 5) : les appels à
  `kernel32`, `shell32`, `ole32`, `user32`, `gdi32` et `shlwapi` (watcher, priorités,
  mémoire ; lecteurs, dossiers connus et Corbeille au jalon 10 ; copie, déplacement,
  icônes, dates locales, programme associé au jalon 11), chacun avec un commentaire
  `SAFETY`. La crate est
  compilée avec `#![deny(unsafe_code)]`, qui l'interdit partout ailleurs. Les découpes de chaînes passent par des indices de
  caractères, jamais par des indices d'octets arbitraires, car une découpe au milieu
  d'un caractère UTF-8 fait paniquer. Tests de propriété : le tokenizer et les stemmers
  ne doivent jamais paniquer, quelle que soit l'entrée. Les tokens de plus de 64
  caractères sont ignorés.
- **PDF** (jalon 1) : risques de bombe de décompression et de récursion profonde. Un
  débordement de pile arrête tout le processus et ne se rattrape pas. Parades : les
  variantes `*_with_limit` de lopdf, une taille maximale par fichier, une gestion
  d'erreur fichier par fichier. En dernier recours, extraction dans un thread à pile
  dédiée ou dans un processus séparé.
- **DOCX et PPTX** (jalon 4, réalisé) : lecteurs ZIP et XML écrits de zéro. Bombe ZIP :
  décompression arrêtée à la limite (64 Mo par partie, 256 Mo par document), taille
  annoncée jamais crue, CRC-32 vérifié. XML : la DTD est sautée sans être lue, donc XXE
  et « milliard de rires » sont impossibles par construction.
- **OCR** (jalon 4, réalisé) : Tesseract est écrit en C++, il tourne donc en
  sous-processus (priorité basse, un thread, 120 s au plus) pour qu'un plantage reste
  isolé. L'image est recopiée sous un nom ASCII dans un dossier temporaire propre à
  chaque instance.
- **Interface** (jalon 6, réalisé) : les extraits arrivent en morceaux `{ texte,
  surligné }`, affichés comme du texte par Vue (jamais `v-html`) : un fichier contenant
  du HTML ne peut rien exécuter. CSP stricte (`script-src 'self'`, rien vers
  l'extérieur). La fenêtre de recherche n'ouvre que des chemins présents dans l'index ;
  l'explorateur (jalon 10) ouvre ce qu'il montre, comme un double-clic (`open_path`), et
  n'écrit sur le disque que par trois opérations qui refusent plutôt que de risquer :
  renommer sans écraser, créer, Corbeille sans suppression définitive
  ([`jalon10.md`](jalon10.md), section 10). Aucun plugin n'est
  exposé au JavaScript ; il ne peut qu'écouter deux événements et appeler les commandes
  de l'application. Voir [`jalon6.md`](jalon6.md), section 9.
- **Index** : il contient le texte des documents privés. Il est stocké dans le profil
  utilisateur et n'est jamais versionné.
- **Supply chain** : le minimum de dépendances, et aucune pour l'indexation elle-même
  (seulement `lopdf`, `encoding_rs`, `walkdir` pour lire, `flate2` pour décompresser, déjà
  présente via `lopdf`, et `clap` pour le CLI). `lopdf`
  est utilisée sans ses features par défaut (pas de `rayon` ni de `chrono`).

---

## 9. Décisions prises

1. **Racinisation écrite de zéro**, selon les algorithmes Snowball français et Porter2
   anglais. Elle est validée contre les listes de référence complètes publiées par
   Snowball (licence BSD), versionnées dans `tests/fixtures/stem/`. Elle fait l'objet
   d'un commit séparé dans le jalon 1.
2. **Suppression des accents** par une table écrite à la main, sans dépendance.
3. **Architecture des sections 1 à 5** validée pour le jalon 1. La section 6 reste
   provisoire.

**Écarts entre la proposition et le code du jalon 1**, décidés pendant l'implémentation :

4. **Langue par document** plutôt qu'une règle mot par mot, et requêtes racinisées dans
   les deux langues (section 3).
5. **Table des clés sans accents** dans l'index, pour que les requêtes tapées sans
   accents fonctionnent, même à une autre flexion (section 3).
6. **Un seul `String` par document** et des débuts d'unité, au lieu d'un bloc de texte
   par ligne (section 2).
7. **Modules regroupés** : `location.rs` à part, et `index/` découpé au jalon 2 en
   `mod.rs` (types et trait) et `memory.rs`.

**Écarts du jalon 2 :**

8. **Analyse au fil de l'eau** avec un cache de mots (par document, puis partagé par le
   lot depuis le jalon 7), au lieu d'une liste complète
   des tokens. Sur un `.log` de 40 Mo, on passe de 16 s et ~700 Mo à 3,5 s et ~240 Mo.
9. **Un seul fichier par segment** au lieu de quatre (section 6).
10. **Pas de `mmap`** : lecture complète du segment au jalon 2, postings lus à la demande
    depuis le jalon 7 (section 6).
11. **Trait `IndexRead`** : les requêtes fonctionnent sur l'index en mémoire comme sur
    l'index disque.
12. **Commandes** : `index`, `search` et `stats` travaillent sur l'index enregistré, au
    lieu de reconstruire l'index à chaque recherche.

**Décisions du jalon 3 :**

13. **Recherche approchée automatique** pour un mot absent du vocabulaire, et forcée par
    `mot~` (choix A). Un mot qui existe n'est jamais corrigé d'office.
14. **Automate de Levenshtein simulé** (lignes de programmation dynamique) plutôt que
    construit d'avance (Schulz-Mihov) : même résultat, beaucoup moins de code.
15. **Phrase exacte au niveau des racines**, et place d'un mot vide = n'importe quel mot :
    ce sont les limites de ce que l'index stocke, assumées plutôt que de stocker le texte.
16. **Tri dans `core`** et non dans la CLI, pour l'interface du jalon 6.

**Décisions du jalon 4 :**

17. **ZIP et XML écrits de zéro** (0 crate de plus), `flate2` réutilisée.
18. **DOCX localisé au paragraphe non vide**, PPTX à la diapositive dans l'ordre de
    `presentation.xml`, notes de l'orateur rattachées à leur diapo.
19. **OCR en sous-processus, désactivé par défaut** (`--ocr`), avec un cache du texte
    reconnu dans le dossier d'index.
20. **Format d'index version 2** : unités paragraphe (2) et diapositive (3).

**Décisions du jalon 5 :**

21. **Watcher par FFI écrite à la main** (`ReadDirectoryChangesW`, 5 fonctions de
    `kernel32`), aucune crate de plus ; le watcher n'est qu'un déclencheur de la
    réconciliation, qui compare toujours le disque à l'index.
22. **Suppressions dans le manifeste** plutôt que dans des fichiers à part, pour qu'un
    fichier modifié (nouveau segment + suppression) soit validé d'un seul coup.
23. **Identifiants globaux denses** (sans les supprimés) : le module `query` est inchangé.
24. **Manifeste version 2**, segments inchangés (version 2) ; manifeste v1 encore lu.
25. **OCR toujours désactivé par défaut** (confirmé) ; changer l'option reconstruit l'index.

**Décisions du jalon 6 :**

26. **Extraits par relecture du fichier** et retour aux positions de l'index, plutôt que
    stocker le texte : format inchangé, surlignage exact (fautes, accents, phrases).
27. **Moteur de l'application sans Tauri** (`engine.rs`), testé avec `cargo test`.
28. **Aucun serveur, même en développement** : pas de `devUrl`, l'interface est servie
    par le protocole interne ; CSP stricte, aucun plugin exposé au JavaScript.
29. **Tesseract non embarqué** ; lancement au démarrage en option, désactivé par défaut.
30. **Priorité basse par thread** (`THREAD_MODE_BACKGROUND_BEGIN`) : CPU et disque du
    seul thread d'indexation, l'interface garde la priorité normale.
31. **Jalon 7** ([`jalon7.md`](jalon7.md)) : mesurer avant d'optimiser, avec un banc
    d'essai sans dépendance nouvelle. Extraction en parallèle (un quart des cœurs, 1 à 4
    threads ; 1 avec l'OCR), analyse sur le thread appelant, résultats remis dans l'ordre
    du parcours (segments identiques). Cache de mots partagé par le lot et FxHash. Date
    prise dans la liste du dossier pour conclure « inchangé ». Postings lus à la demande
    (fichiers ouverts en partage avec suppression). `search_top` : seuls les meilleurs
    sont triés et localisés. Vocabulaire mis à plat par instantané pour la recherche
    approchée. Format sur disque inchangé.
32. **Jalon 8** ([`jalon8.md`](jalon8.md)) : analyse dans les threads d'extraction
    (`Analyzer`, un par thread ; le thread appelant ne fait que l'ajout au lot, dans
    l'ordre du parcours : segments toujours identiques). Rang des chemins par instantané
    pour les égalités de score. CRC en slicing-by-16, vérification complète gardée à
    l'ouverture (le report en arrière-plan aurait affaibli la garantie). Postings écrits au
    fil de l'eau. Format sur disque inchangé.
33. **Jalon 9** ([`jalon9.md`](jalon9.md)) : profil de l'analyse étape par étape
    (`indexfiles-bench analyze`). Mots vides dans une seule table FxHash, découpage avec
    chemin rapide ASCII, cache de mots sur une table écrite de zéro (`StrMap`, taille
    mesurée et non estimée). 64 fichiers en cours par thread, mais une interruption ne lit
    plus ceux encore en file. Positions sautées sans être décodées. Format inchangé.
34. **Jalon 10** ([`jalon10.md`](jalon10.md)) : explorateur de fichiers dans une deuxième
    fenêtre, tous les lecteurs, opérations sûres seulement (renommer sans écraser, nouveau
    dossier, Corbeille avec refus préalable et `FOF_WANTNUKEWARNING`). Logique dans le cœur
    (`browse`), recherche limitée au dossier avant le classement, recherche par nom sans
    index de plus, surveillance d'un seul dossier. Format sur disque inchangé.
35. **Jalon 11** ([`jalon11.md`](jalon11.md)) : copier et déplacer par `CopyFileExW` et
    `MoveFileExW` sans remplacement (le système refuse d'écraser), déplacement entre
    volumes qui ne retire que les fichiers copiés et inchangés ; file de transferts unique,
    arrêtée proprement à la fermeture. Filtres `type:` et `modifié:` (heure locale) retirés
    avant l'analyse syntaxique, appliqués avant le classement. Ouverture à la bonne page
    selon le programme associé. Icônes de Windows, encodeur PNG écrit de zéro. Onglets,
    arbre, presse-papiers interne, glisser-déposer HTML. Format sur disque inchangé.

## 10. Environnement de développement

Rust est installé sur D: (`RUSTUP_HOME=D:\Rust\rustup`, `CARGO_HOME=D:\Rust\cargo`), avec
les MSVC Build Tools dans `D:\BuildTools`. Toolchain `stable-x86_64-pc-windows-msvc`.
