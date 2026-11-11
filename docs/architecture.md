# Architecture

Statut : **jalon 1 réalisé**. Les sections 1 à 5 décrivent le code tel qu'il est, et les
écarts avec la proposition initiale sont listés en section 9. La section 6 (format disque)
reste **provisoire** : elle sert à vérifier que les choix du jalon 1 ne bloqueront pas les
jalons 2 et 5.

---

## 1. Découpage en crates et modules

```
IndexFiles/
├── Cargo.toml                  workspace
├── crates/
│   ├── core/  (indexfiles-core, bibliothèque, tout le moteur)
│   │   └── src/
│   │       ├── lib.rs          build_index : parcours + extraction + indexation
│   │       ├── location.rs     Location, LocationMap (position → page/ligne)
│   │       ├── extract/        lecture des formats → texte + localisation
│   │       │   ├── mod.rs      Extracted, choix selon l'extension, taille max
│   │       │   ├── text.rs     TXT, Markdown, code (BOM, CRLF, UTF-16, Windows-1252)
│   │       │   └── pdf.rs      PDF page par page (crate lopdf)
│   │       ├── analysis/       ÉCRIT DE ZÉRO
│   │       │   ├── tokenizer.rs   découpage en tokens + positions
│   │       │   ├── normalize.rs   minuscules + suppression des accents
│   │       │   ├── stopwords.rs   listes FR et EN
│   │       │   ├── stem/          racinisation FR et EN (Snowball, traduit à la main)
│   │       │   └── mod.rs         pipeline complet, détection de langue
│   │       ├── index/          ÉCRIT DE ZÉRO
│   │       │   └── mod.rs         Posting, DocMeta, InMemoryIndex
│   │       ├── query/          ÉCRIT DE ZÉRO
│   │       │   ├── parser.rs      requête texte → AST
│   │       │   ├── boolean.rs     évaluation par fusion de listes triées
│   │       │   └── mod.rs         search() : évaluation + localisation des résultats
│   │       └── walk.rs         parcours des dossiers et exclusions
│   │   └── tests/              intégration : corpus, listes Snowball, robustesse
│   └── cli/   (indexfiles-cli, binaire `indexfiles` : arguments, affichage)
├── tests/fixtures/             corpus versionné + listes de référence Snowball
└── docs/
```

**Pourquoi un workspace avec une bibliothèque et un CLI ?** Au jalon 6, Tauri appellera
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
enum UnitKind { Page, Line }          // Slide s'ajoutera au jalon 4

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
    token_count: u32,          // longueur du document, nécessaire à BM25 au jalon 3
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
- Les guillemets sont ignorés pour l'instant : la phrase exacte arrive au jalon 3.

**Sortie du CLI au jalon 1** : on liste les fichiers trouvés avec la localisation de la
première occurrence, par exemple `cours/signal.pdf  (page 3)`, triés par chemin. Il n'y a
pas encore de classement ; BM25 arrive au jalon 3.

```
indexfiles search <dossier> "<requête>" [--exclude <motif>]... [--limit N] [-v]
indexfiles stats  <dossier> [--exclude <motif>]... [-v]   # documents, termes, temps
```

Au jalon 1, l'index est reconstruit à chaque commande, puisque rien n'est encore persisté.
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

---

## 6. Format sur disque : provisoire, pour les jalons 2 et 5

Il faut une seule conception qui couvre la persistance (jalon 2), les mises à jour
incrémentales, la résistance aux crashs et la recherche concurrente (jalon 5). On propose
des **segments immuables avec un manifeste remplacé de façon atomique**, le principe de
Lucene, mais réimplémenté ici.

```
.index/
├── MANIFEST          génération courante, liste des segments, somme de contrôle
├── seg_000001.terms  vocabulaire trié, préfixes partagés par blocs, index clairsemé
├── seg_000001.post   postings : nb de docs, puis DocId en delta+varint, tf, positions en delta+varint
├── seg_000001.docs   table des documents : chemin, mtime, taille, token_count, LocationMap
└── seg_000001.del    bitmap des documents supprimés ou remplacés (tombstones)
```

- **Immuable** : un segment écrit n'est plus jamais modifié. Ajouter ou modifier un
  fichier crée un nouveau petit segment, et l'ancienne version du document est marquée
  dans le `.del` de son segment. Des segments sont fusionnés en tâche de fond.
- **Résistance aux crashs** : on écrit le segment, on appelle `fsync`, puis on écrit
  `MANIFEST.tmp`, on appelle `fsync` et on fait un `rename` atomique sur `MANIFEST`. Sous
  Windows, `std::fs::rename` utilise `MoveFileExW` avec `REPLACE_EXISTING`. Un crash
  laisse donc soit l'ancien manifeste, soit le nouveau, jamais un état mélangé. Au
  démarrage, les fichiers non référencés par le manifeste sont supprimés.
- **Concurrence** : un lecteur prend un *instantané* `Arc<Snapshot>` (la liste des
  segments à un instant donné) et l'utilise sans verrou. L'indexeur publie un nouvel
  instantané quand il a fini. Les recherches ne bloquent jamais l'indexation, et
  inversement.
- **Vocabulaire trié** : il donne la recherche dichotomique, le parcours ordonné pour
  l'automate de Levenshtein du jalon 3 et une bonne compression par préfixes partagés.
- **Lecture** : `mmap` (crate `memmap2`) est envisagé pour ne pas charger tout l'index en
  RAM. À décider au jalon 2 avec des mesures.

Le détail octet par octet (en-têtes, versions, sommes de contrôle) sera écrit au début du
jalon 2.

---

## 7. Avis sur la stack proposée

- **Rust pour le cœur : oui.** Mémoire maîtrisée, pas de ramasse-miettes, de vrais
  threads, et le binaire se distribue seul. C'est le bon outil pour un index compact.
- **Tauri 2 : oui.** WebView2 est préinstallé sous Windows 11 et l'empreinte est d'environ
  30 Mo contre plus de 150 Mo pour Electron. Le raccourci global et la fenêtre sans bordure
  sont gérés par des plugins officiels.
- **Vue 3 : rien à redire.** Svelte serait un peu plus léger, mais l'écart ne compte pas
  pour une fenêtre de résultats. On garde Vue si tu le connais.
- **Tesseract : c'est le point faible sous Windows.** Le lier en C (`leptess`) passe par
  vcpkg ou Leptonica, ce qui est pénible sur un laptop modeste. Trois options, à trancher
  au jalon 4 :
  1. **Appeler `tesseract.exe` en sous-processus** (installé à part ou embarqué dans
     l'application, avec les modèles `fra` et `eng`). Un plantage de l'OCR ne fait pas
     tomber l'indexeur, et on peut le lancer en priorité basse. C'est ma préférence
     actuelle.
  2. **L'OCR intégré à Windows** (`Windows.Media.Ocr`, via la crate `windows`) : local et
     sans installation, mais réservé à Windows, avec une qualité moindre sur les formules
     et les scans dégradés.
  3. Lier Tesseract en C : la meilleure intégration, mais la compilation la plus coûteuse.

  Les PDF scannés demandent aussi de *rendre* les pages en images (pdfium, en DLL), ce
  qui fait une dépendance de plus à prévoir au jalon 4.

---

## 8. Sécurité

Le moteur lit **tous** les fichiers de l'utilisateur, y compris des fichiers téléchargés.
La surface d'attaque est donc surtout la lecture des formats.

- **Code du moteur** : aucun `unsafe`. Les découpes de chaînes passent par des indices de
  caractères, jamais par des indices d'octets arbitraires, car une découpe au milieu
  d'un caractère UTF-8 fait paniquer. Tests de propriété : le tokenizer et les stemmers
  ne doivent jamais paniquer, quelle que soit l'entrée. Les tokens de plus de 64
  caractères sont ignorés.
- **PDF** (jalon 1) : risques de bombe de décompression et de récursion profonde. Un
  débordement de pile arrête tout le processus et ne se rattrape pas. Parades : les
  variantes `*_with_limit` de lopdf, une taille maximale par fichier, une gestion
  d'erreur fichier par fichier. En dernier recours, extraction dans un thread à pile
  dédiée ou dans un processus séparé.
- **DOCX et PPTX** (jalon 4) : bombe ZIP, XML piégé. Parades : limite de taille
  décompressée, aucune résolution d'entités externes.
- **OCR** (jalon 4) : Tesseract est écrit en C, il tourne donc en sous-processus pour
  qu'un plantage reste isolé.
- **Interface** (jalon 6) : les extraits sont échappés avant le surlignage, contre le
  XSS dans la WebView. On n'ouvre que des chemins présents dans l'index. Les
  permissions (capabilities) Tauri sont réduites au strict nécessaire.
- **Index** : il contient le texte des documents privés. Il est stocké dans le profil
  utilisateur et n'est jamais versionné.
- **Supply chain** : le minimum de dépendances, et aucune pour l'indexation elle-même
  (seulement `lopdf`, `encoding_rs`, `walkdir` pour lire, et `clap` pour le CLI). `lopdf`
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
7. **Modules regroupés** : `index/mod.rs` au lieu de trois fichiers, et `location.rs` à
   part. Ils seront redécoupés au jalon 2, quand le format disque arrivera.

## 10. Environnement de développement

Rust est installé sur D: (`RUSTUP_HOME=D:\Rust\rustup`, `CARGO_HOME=D:\Rust\cargo`), avec
les MSVC Build Tools dans `D:\BuildTools`. Toolchain `stable-x86_64-pc-windows-msvc`.
