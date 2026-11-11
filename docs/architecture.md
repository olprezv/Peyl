# Architecture : proposition (à valider avant de coder)

Statut : **validée pour le jalon 1** (voir section 9). Les sections 1 à 5 décrivent le jalon 1 et sont prêtes à
coder. La section 6 (format disque) est **provisoire** : elle sert à vérifier que les
choix du jalon 1 ne bloqueront pas les jalons 2 et 5.

---

## 1. Découpage en crates et modules

```
IndexFiles/
├── Cargo.toml                  workspace
├── crates/
│   ├── core/  (indexfiles-core, bibliothèque, tout le moteur)
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── extract/        lecture des formats → texte + localisation
│   │       │   ├── mod.rs      trait Extractor, choix selon l'extension
│   │       │   ├── text.rs     TXT, Markdown, code (BOM, CRLF, UTF-16, Windows-1252)
│   │       │   └── pdf.rs      PDF page par page (crate lopdf)
│   │       ├── analysis/       ÉCRIT DE ZÉRO
│   │       │   ├── tokenizer.rs   découpage en tokens + positions
│   │       │   ├── normalize.rs   minuscules + suppression des accents
│   │       │   ├── stopwords.rs   listes FR et EN
│   │       │   ├── stem/          racinisation FR et EN (voir question 2)
│   │       │   └── mod.rs         Analyzer = pipeline complet
│   │       ├── index/          ÉCRIT DE ZÉRO
│   │       │   ├── postings.rs    Posting, PostingList
│   │       │   ├── docs.rs        DocTable, LocationMap
│   │       │   └── memory.rs      InMemoryIndex (construction et lecture)
│   │       ├── query/          ÉCRIT DE ZÉRO
│   │       │   ├── parser.rs      requête texte → AST
│   │       │   └── boolean.rs     évaluation par fusion de listes triées
│   │       └── walk.rs         parcours des dossiers et exclusions
│   └── cli/   (indexfiles-cli, binaire mince : arguments, affichage)
├── tests/fixtures/             petit corpus versionné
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

L'extracteur ne connaît rien à l'index. Il produit une suite de **blocs de texte**, chacun
avec sa localisation :

```rust
enum Location { Page(u32), Slide(u32), Line(u32) }   // Slide servira au jalon 4

struct TextBlock { location: Location, text: String }

trait Extractor {
    fn extract(&self, path: &Path) -> Result<Vec<TextBlock>, ExtractError>;
}
```

- **TXT, Markdown, code** : on lit les octets puis on choisit l'encodage dans cet ordre :
  BOM UTF-8 (retiré), BOM UTF-16 LE/BE, UTF-8 valide, sinon Windows-1252 en repli. Le
  repli ne peut pas échouer, donc aucun fichier texte ne fait paniquer. On produit un bloc
  par ligne et on accepte `\r\n` comme `\n`. Au jalon 1, le Markdown est traité comme du
  texte brut : `#`, `*` et `` ` `` deviennent de simples séparateurs.
- **PDF** : un bloc par page. Si une page échoue (police exotique, flux corrompu), on la
  saute et les autres restent indexées. Un PDF scanné donne des pages vides, que l'OCR
  traitera au jalon 4.
- **Garde-fous** : taille maximale par fichier (50 Mo, réglable). Une erreur est
  journalisée puis le fichier est ignoré.

---

## 3. Analyse : du texte aux termes (écrit de zéro)

Le même `Analyzer` sert à l'indexation **et** aux requêtes. C'est la condition pour qu'un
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
2. **Minuscules** : `char::to_lowercase`, compatible Unicode.
3. **Stop words** : listes FR et EN (environ 150 mots chacune), testées **avant** la
   racinisation sur la forme accentuée.
4. **Racinisation** : algorithmes Snowball français et anglais (Porter2). Chaque terme
   passe par les deux. Sans détection de langue, on applique le stemmer français aux mots
   qui contiennent un caractère français ou qui finissent par un suffixe typiquement
   français, et l'anglais sinon. Cette règle est simple et explicable, et on la mesurera.
   Exemples : `calculer`, `calculé`, `calculs` et `calcul` donnent tous `calcul`.
5. **Suppression des accents en dernier** : le stemmer français a besoin des accents
   (`é`, `è`, `ê` changent les règles), donc on les retire après. Une table écrite à la
   main couvre le latin étendu : `é` → `e`, `œ` → `oe`, `ß` → `ss`, `ç` → `c`, etc.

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
    token_count: u32,          // longueur du document, nécessaire à BM25 au jalon 3
    locations: LocationMap,
}

// Passage d'une position à sa page ou sa ligne. On ne stocke que les changements :
// [(0, Page 1), (412, Page 2), (980, Page 3)]
// On cherche la page de la position p par recherche dichotomique.
struct LocationMap(Vec<(u32, Location)>);

struct InMemoryIndex {
    vocab: HashMap<String, TermId>,   // terme → identifiant
    postings: Vec<PostingList>,       // indexé par TermId
    docs: Vec<DocMeta>,               // indexé par DocId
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
- **La `LocationMap` creuse** : une entrée par page, au lieu d'une entrée par token. Pour
  un fichier texte, une entrée par ligne non vide, ce qui reste raisonnable.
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
- Chaque mot passe par l'`Analyzer`. Si c'est un stop word, il disparaît : `le AND
  fourier` équivaut à `fourier`. Si toute la requête se vide, le résultat est vide, avec
  un message.

**Sortie du CLI au jalon 1** : on liste les fichiers trouvés avec la localisation de la
première occurrence, par exemple `cours/signal.pdf  (page 3)`, triés par chemin. Il n'y a
pas encore de classement ; BM25 arrive au jalon 3.

```
indexfiles search <dossier> "<requête>" [--exclude <motif>]...
indexfiles stats  <dossier>    # nombre de documents, de termes, de postings, temps
```

Au jalon 1, l'index est reconstruit à chaque commande, puisque rien n'est encore persisté.
Exclusions par défaut : `.git`, `node_modules`, `target`, `.venv`, `__pycache__`, `.idea`,
`.vscode`.

**Tests du jalon 1**

- Tests unitaires : tokenizer (élisions, `_`, Unicode, CRLF, token trop long),
  normalisation des accents, stop words, stemmers (`calculer` et `calcul` donnent le même
  terme), tri et fusion des posting lists, parseur (précédence, parenthèses, erreurs),
  évaluation booléenne.
- Tests d'intégration sur `tests/fixtures/` :
  - un `.txt` en UTF-8 avec BOM et CRLF ;
  - un `.txt` en Windows-1252 avec accents ;
  - un `.md` ;
  - un `.rs` ou `.py` ;
  - un PDF réel de 3 pages, avec un mot connu sur une page connue. Le test vérifie la
    page retournée.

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
- **Supply chain** : le minimum de dépendances, et aucune pour le cœur.

---

## 9. Décisions prises

1. **Racinisation écrite de zéro**, selon les algorithmes Snowball français et Porter2
   anglais. Elle est validée contre les listes de référence complètes publiées par
   Snowball (licence BSD), versionnées dans `tests/fixtures/stem/`. Elle fait l'objet
   d'un commit séparé dans le jalon 1.
2. **Suppression des accents** par une table écrite à la main, sans dépendance.
3. **Architecture des sections 1 à 5** validée pour le jalon 1. La section 6 reste
   provisoire.

## 10. Prérequis restant

Installer la chaîne Rust (`RUSTUP_HOME` et `CARGO_HOME` sur D:) et les MSVC Build Tools.
Le code du jalon 1 commence une fois `cargo --version` fonctionnel.
