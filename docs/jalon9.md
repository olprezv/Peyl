# Jalon 9 : performance, troisième passe

Statut : **terminé**. Ce jalon continue les pistes de `jalon8.md` (section 7) : il
**mesure l'analyse étape par étape** (nouvelle commande du banc), corrige ce que la mesure
montre (détection de la langue, découpage, cache de mots), élargit la file de l'indexation
parallèle, et accélère la lecture des positions. Format sur disque **inchangé** ; l'index
du banc écrit par le jalon 9, une fois compacté, est **identique octet pour octet** à celui
du jalon 7.

**Conditions de mesure.** Le portable de développement était très chargé pendant tout le
jalon (d'autres programmes gourmands ouverts, 3,8 Go de mémoire libre sur 16) : la même
passe a varié de 30 à 50 % d'un lancement à l'autre, et l'antivirus a freiné plusieurs
premiers lancements (jusqu'à 144 s pour une passe de 30). D'où trois règles :

1. comparer **en alternance** l'ancien et le nouveau binaire, plusieurs fois ;
2. pour les petites optimisations, comparer **dans le même processus** (le profil de
   l'analyse, section 2) ;
3. ne compter comme gain que ce qui dépasse nettement le bruit ; les essais sans gain
   mesurable sont écartés et notés comme tels (section 8).

---

## 1. Résumé

Corpus synthétique (20 003 fichiers), à chaud, lancements alternés du binaire du jalon 8
et de celui du jalon 9, le même jour.

| mesure | jalon 8 | jalon 9 |
|---|---|---|
| indexation, 3 threads | 31,6 à 37,2 s | **24,9 à 25,9 s** |
| indexation, 1 thread | 68 à 73 s | 59 à 97 s (non concluant, voir dessous) |
| pic de mémoire, 3 threads | 263 à 270 Mo | **251 à 254 Mo** |
| pic de mémoire, 1 thread | 222 à 225 Mo | **209 Mo** |
| cache de mots d'un analyseur (97 000 formes) | 17,5 Mo réels | **9,5 Mo** |
| détection de la langue (60 Mo de texte) | 0,91 s | **0,44 s** |
| `iterator` (doc Rust, 1 794 résultats) | 3,0 à 3,2 ms | **0,7 à 0,8 ms** |
| `"returns an iterator over the"` (doc Rust) | 14,7 ms | 11 à 12 ms |

**À 1 thread** (le cas d'un portable à 4 cœurs), la mesure n'a pas pu trancher : pendant
cette série, la machine était encore plus chargée (les mêmes passes prenaient ~40 s une
heure plus tôt), et deux passes du jalon 8 ont été freinées par l'antivirus (234 et 436 s,
écartées). L'analyse cumulée va de 24 à 42 s pour le jalon 9 et de 31 à 40 s pour le
jalon 8. Seul le **pic de mémoire** baisse nettement. Le profil de l'analyse (section 2),
mesuré dans un seul processus, montre l'effet attendu à 1 thread : détection deux fois
plus rapide, découpage plus rapide de 15 %, cache presque deux fois plus petit.

Ce qui a été fait, dans l'ordre des commits :

1. **profil de l'analyse** (`indexfiles-bench analyze`) ;
2. **mots vides** dans une seule table FxHash, **minuscules** dans un tampon réutilisé ;
3. **découpage** avec un chemin rapide pour l'ASCII ;
4. **cache de mots compact** (`StrMap`, écrite de zéro) ;
5. **file de 64 fichiers par thread** au lieu de 8, mesure de l'**inactivité des threads**,
   rangs des chemins calculés en avance dans l'application ;
6. **positions sautées sans être décodées** ;
7. **interruption rapide** : les fichiers en file ne sont plus lus après une interruption.

---

## 2. Mesurer l'analyse étape par étape

### 2.1 La commande `indexfiles-bench analyze`

```
indexfiles-bench analyze <corpus> [--every 8]
```

Elle extrait un fichier sur `every` et **garde les textes en mémoire** (60 Mo pour un sur
huit), puis chronomètre chaque étape seule, sur les mêmes textes, trois fois, en gardant
le meilleur temps (`crates/bench/src/profile.rs`) :

| ligne | ce qui est chronométré |
|---|---|
| détection de la langue | `detect_language` de chaque document |
| découpage en tokens | `tokenize` de chaque unité, tokens comptés |
| découpage, version actuelle / du jalon 8 (alterné) | les deux découpages, 5 fois chacun en alternance, dans le même processus |
| découpage + recherche dans le cache | une `FxHashMap<Box<str>, u32>` déjà remplie (une table de la bibliothèque standard, pas la `StrMap` du jalon 9 : la ligne donne l'ordre de grandeur d'une recherche par token) |
| cache d'un analyseur | mémoire du processus avant et après avoir rempli un `Analyzer`, comparée à ce que l'analyseur calcule de lui-même |
| analyse complète | `Analyzer::analyze`, cache chaud |
| analyse + ajout au lot | `analyze` puis `InMemoryIndex::add_analyzed`, cache froid |

### 2.2 Ce que le premier profil a montré

60,2 Mo de texte, 9,1 millions de tokens :

| étape | par token |
|---|---|
| détection de la langue | **82 ns** |
| découpage en tokens | 36 ns |
| recherche dans le cache | +66 ns |
| analyse complète | 311 ns |

**La détection de la langue coûtait plus que le découpage**, alors qu'elle ne regarde que
les 2 000 premiers tokens de chaque document : sur ce corpus, cela fait la moitié des
tokens. C'était 27 % de l'analyse.

---

## 3. Détection de la langue

Pour chacun des 2 000 premiers tokens, la détection :

1. allouait une `String` en minuscules (`normalize::lowercase`) ;
2. la cherchait dans **deux** `HashSet<&str>`, français puis anglais, hachés par SipHash,
   le hachage lent de la bibliothèque standard (voir `jalon7.md`, 5.1).

Maintenant (`analysis/stopwords.rs`, `analysis/normalize.rs`) :

```rust
pub const FR: u8 = 1;
pub const EN: u8 = 2;
fn table() -> &'static FxHashMap<&'static str, u8>   // mot vide → FR, EN ou FR | EN
pub fn flags(word: &str) -> u8
pub fn lowercase_into(token: &str, out: &mut String)  // tampon réutilisé
```

- **Une seule table**, une seule recherche par token, hachée par FxHash. Elle sait pour
  chaque mot s'il est vide en français, en anglais ou dans les deux (`a`, `on`…) : la
  détection ne compte que les mots propres à une langue, exactement comme avant.
- **Un seul tampon** pour les minuscules, réutilisé d'un token à l'autre. Pour un token
  ASCII (le cas le plus courant), conversion octet par octet : un token ASCII ne peut pas
  contenir de marque combinante, donc rien à recomposer.
- `is_french`, `is_english` et `is_stopword` passent par la même table.

**Effet** : détection **0,91 → 0,44 s** sur 60 Mo (deux fois plus rapide), constant d'un
lancement à l'autre.

---

## 4. Découpage : un chemin rapide pour l'ASCII

Le découpage du jalon 1 décode chaque caractère (`char_indices`) et appelle
`char::is_alphanumeric`. Maintenant (`analysis/tokenizer.rs`) :

```rust
const ASCII_TOKEN: [bool; 128]   // [0-9A-Za-z]
```

- un octet ASCII est sa propre classe, lue dans une table de 128 cases ; on avance avec
  `position` sur la tranche d'octets ;
- dès qu'un octet n'est pas ASCII, on décode le caractère et l'on consulte les tables
  Unicode, comme avant (lettres accentuées, marques combinantes, autres écritures).

Le résultat est **exactement** celui du découpage caractère par caractère : un test garde
l'ancienne version comme référence et compare les deux sur 3 000 textes tirés au hasard,
mêlant ASCII, accents précomposés et décomposés, marques isolées, chiffres arabes, chinois,
ligatures, émojis et ponctuation Unicode.

**Effet** : **15 %** (34 contre 41 ns par token), mesuré en alternance dans le même
processus. Moins que prévu : le découpage était déjà proche de la vitesse de la mémoire
pour de l'ASCII, et le coût restant tient surtout au travail par token, pas par octet. Une
première version, octet par octet avec `bytes.get(i)`, n'était pas plus rapide du tout.

---

## 5. Le cache de mots compact

### 5.1 Ce que coûtait le cache

Le profil mesure aussi la **mémoire réelle** d'un analyseur rempli : **17,5 Mo pour 97 000
formes écrites**, soit environ 180 octets par forme, alors que l'analyseur s'en estimait
11,5. Avec 3 threads, trois caches : ~54 Mo, ce qui expliquait le pic du jalon 8. En cause :

- chaque mot était une petite allocation à part (`Box<str>`), avec son en-tête ;
- le texte de chaque terme était gardé **deux fois** (`term_ids` et `term_text`) ;
- la table de la bibliothèque standard a ses propres frais, et comparer une clé oblige à
  suivre un pointeur.

### 5.2 `StrMap` (`core/src/index/strmap.rs`, écrite de zéro)

```text
text    : "calculCalculdonnéestransform…"      toutes les clés, bout à bout
entries : [(début, longueur, hachage, valeur), …]   dans l'ordre d'insertion
slots   : [0, 3, 0, 1, 0, 0, 2, …]              0 = vide, sinon n° d'entrée + 1
```

- **Adressage ouvert**, sondage linéaire, table de taille puissance de deux remplie au plus
  à moitié : une recherche lit le plus souvent une case puis une entrée.
- **Le hachage (64 bits) est gardé dans l'entrée** : la chaîne n'est lue (dans `text`) que
  si les hachages sont égaux. L'indice de case vient des bits de poids fort du hachage
  multiplié par la constante de Fibonacci.
- **Le numéro d'entrée sert de numéro** : pour les termes, c'est le numéro du terme dans
  l'analyseur, et `key(numéro)` rend son texte. Plus besoin d'une seconde table.
- **Pas de suppression** : le cache est vidé d'un coup.

L'analyseur devient :

```rust
words: [StrMap<(u32, u32)>; 2],   // token brut → (forme, terme), par langue
forms: Vec<(u32, u32)>,           // clé sans accents de chaque forme, dans `unaccented`
unaccented: String,
terms: StrMap<()>,                // numéro du terme = numéro d'entrée
```

Le **terme est rangé avec la forme** dans `words` : un accès de moins par token (la table
`forms`, trop grande pour le cache du processeur, n'est lue qu'à la première occurrence
d'une forme dans un document).

**La taille du cache est maintenant mesurée**, pas estimée : `Analyzer::bytes` additionne
les capacités réservées de ses tables. Le seuil de remise à zéro (`CACHE_BYTES`, 16 Mo)
porte donc sur de vrais octets. Conséquence : au jalon 8, le seuil de 16 Mo estimés valait
environ 24 Mo réels ; il en vaut maintenant 16, et un analyseur y loge un peu plus de
formes qu'avant (environ 165 000 au lieu de 135 000).

### 5.3 Effet

| | jalon 8 | jalon 9 |
|---|---|---|
| mémoire réelle d'un analyseur (97 000 formes) | 17,5 Mo | **9,3 à 9,7 Mo** |
| mémoire calculée par l'analyseur | 11,5 Mo (estimée) | 9,2 Mo (capacités) |
| analyse complète, cache chaud | 2,26 à 2,62 s | 2,29 à 2,61 s (inchangé) |
| analyse + ajout au lot, cache froid | 3,76 à 3,84 s | 3,43 à 3,66 s |

Deux tests vérifient que le cache ne change rien au résultat (jalon 8) : un analyseur qui a
servi ou qui a été vidé rend le même document, et un analyseur neuf par document, un seul,
ou deux en alternance donnent le même segment. `StrMap` a ses propres tests (5 000 clés,
croissance, clés absentes proches, clé vide, Unicode).

---

## 6. La file de l'indexation parallèle

### 6.1 Mesurer l'inactivité des threads

Nouveau compteur, `Timings::idle` : le temps que chaque thread d'extraction passe à
attendre un fichier, additionné sur les threads (colonne « inactivité des threads » du
banc). Et l'attente du thread appelant (`Timings::wait`) compte maintenant aussi le temps
où il est bloqué à **envoyer** un fichier, quand la file des tâches est pleine : au jalon 8,
seul le temps passé à attendre un résultat était compté.

Avec 8 fichiers en cours par thread (jalon 8), une reconstruction à 3 threads montrait
11 à 12 s d'attente du thread appelant **et** 38 à 41 s d'inactivité cumulée des threads
(13 s chacun, sur 35) : les deux s'attendaient l'un l'autre. C'est le blocage en tête de
file : les résultats sont traités dans l'ordre du parcours, un gros fichier (un polycopié
de 400 pages) retient tous ceux qui le suivent, et les autres threads, une fois les places
remplies, ne font plus rien.

### 6.2 64 fichiers par thread

`IN_FLIGHT_PER_THREAD` passe de 8 à **64**. La borne en **octets** ne change pas (la
taille cumulée des fichiers en cours ne dépasse pas la moitié du budget mémoire) : la
plupart des fichiers sont petits : 192 places ne coûtent que 15 à 20 Mo de plus au pic.

Quatre passes alternées, 3 threads :

| | 8 par thread | 64 par thread |
|---|---|---|
| total | 35,0 à 38,0 s | **28,7 à 31,2 s** |
| inactivité cumulée des threads | 37,7 à 41,3 s | **17,7 à 20,3 s** |
| pic de mémoire | 234 à 241 Mo | 254 Mo |

(Ces deux binaires ne comptaient pas encore l'envoi bloqué dans l'attente : leur colonne
« attente » n'est pas comparable, et n'est pas reprise ici. Avec le binaire final, le
thread appelant attend encore ~10 s, surtout à l'envoi : les threads sont occupés.)

Le pic remonte de 15 à 20 Mo : plus de documents analysés attendent leur tour. Le cache
compact (section 5) avait fait gagner davantage ; au total, le pic à 3 threads est un peu
plus bas qu'au jalon 8 (section 1).

### 6.3 L'interruption reste rapide

Une file plus longue avait un coût caché : après une interruption (fermeture de
l'application, changement de dossier), tous les fichiers déjà envoyés étaient lus et
analysés jusqu'au bout, jusqu'à 192 avec 3 threads, contre 6 au jalon 7. Or l'application
n'attend le thread d'indexation que quelques secondes (`STOP_TIMEOUT`), puis le laisse
finir seul, et celui-ci garde le verrou de l'index jusqu'au bout.

Maintenant, un thread qui prend un fichier **après** l'interruption ne le lit pas : il le
rend « non lu » (`Done::skipped`). Pour la passe, c'est un fichier déjà vu mais pas encore
lu : rien n'est supprimé, son ancienne version (s'il en avait une) est gardée, et la passe
se dit interrompue. Seuls les fichiers en cours de lecture, un par thread, vont jusqu'au
bout. Un test interrompt une passe de 600 fichiers à 3 threads après 30 ms (58 à 80
fichiers ajoutés selon les essais) : la passe se dit interrompue, rien n'est supprimé, ce
qui est indexé existe, et la passe suivante donne le même index qu'une reconstruction.

### 6.4 Les rangs des chemins, en avance

Dans l'application, le thread de surveillance (priorité basse) calcule le rang des chemins
(`jalon8.md`, section 3) à chaque nouvel instantané : la première recherche à plus de 1 000
résultats ne le paie plus (31 ms sur la doc Rust).

---

## 7. Positions sautées sans être décodées

Pour lire les positions d'un terme dans quelques documents (`positions_in` : phrases,
surlignage), ou la première position dans chacun (`first_positions` : localisation des 50
premiers résultats), il faut passer les positions de tous les documents précédents : elles
sont rangées bout à bout, en varints. Jusqu'ici, elles étaient **décodées** puis jetées.

```rust
impl Cursor<'_> {
    pub fn skip_varints(&mut self, n: u32) -> Result<(), StoreError>
}
```

Un varint se termine par un octet dont le bit de poids fort est à 0 : sauter `n` varints,
c'est compter `n` tels octets. 8 octets à la fois :
`(!mot & 0x8080_8080_8080_8080).count_ones()`, puis octet par octet pour la fin.

- `first_positions` lit la première position d'un document voulu et **saute** les autres ;
- les deux fonctions sautent les documents qui ne servent pas.

Les positions sautées ne sont plus **vérifiées** une à une (seulement bornées : un tampon
trop court donne toujours une erreur, jamais une panique). Elles l'ont été par le CRC de la
section à l'ouverture.

**Effet** (doc Rust, médianes, deux lancements alternés) :

| requête | avant | après |
|---|---|---|
| `iterator` (1 794 résultats) | 3,0 à 3,2 ms | **0,69 à 0,80 ms** |
| `iterator -async` | 3,2 à 3,3 ms | **0,70 à 0,76 ms** |
| `"mutable reference"` | 1,8 à 2,0 ms | 1,6 ms |
| `"returns an iterator over the"` | 14,7 à 14,9 ms | 10,9 à 12,4 ms |
| localisation, `cours` (index synthétique) | 330 à 410 µs | 215 à 255 µs |

La phrase longue ne gagne que ~20 % : ses documents candidats sont nombreux, et toutes
leurs positions doivent bien être décodées.

---

## 8. Essais écartés, et ce qui reste

**Essais sans gain mesurable, retirés :**

- **une file des tâches aussi longue que celle des résultats** (192 chemins au lieu de 3) :
  l'inactivité des threads baissait un peu (14 à 15 s au lieu de 17 à 23), mais pas la
  durée totale (28 à 34 s contre 31 à 35), dans le bruit ;
- **un découpage octet par octet avec `bytes.get(i)`** : pas plus rapide que l'ancien.

**Non mesuré** : l'indexation de la doc Rust (66 000 fichiers, 198 000 termes). C'est le
corpus où le seuil du cache (16 Mo, désormais réels) compte le plus ; elle n'a pas été
relancée, la machine manquant de mémoire (voir `jalon8.md`, section 6).

**Ce qui reste** :

| point | constat | piste |
|---|---|---|
| analyse, hors découpage et cache | ~1 s sur 2,6 (positions, regroupement par terme, document envoyé) | moins d'allocations par document (listes de positions dans un seul tampon) |
| extraction des PDF | la plus lente par octet (`jalon7.md`, 4.2) | dépend de la bibliothèque de lecture PDF |
| thread appelant à 3 threads | ~10 s d'attente, surtout à l'envoi : les threads sont occupés | l'indexation est maintenant limitée par le calcul des threads |
| taille/date | ~5 s de `fs::metadata` sur le thread appelant (machine chargée) | la faire dans les threads, avec l'extraction |
| phrase avec mots fréquents | 11 à 12 ms | toutes les positions des candidats sont décodées |
| mesures | machine très chargée pendant tout le jalon | refaire les mesures sur une machine au repos, ou sur le PC fixe |

---

## 9. Tests ajoutés

| test | ce qu'il vérifie |
|---|---|
| `tokenizer::chemin_rapide_identique_a_la_reference` | découpage rapide = découpage du jalon 1 sur 3 000 textes mêlant ASCII et Unicode |
| `stopwords::listes_sans_doublon` (complété) | la table combinée contient chaque mot vide des deux listes, avec ses langues |
| `strmap::insertion_recherche_et_croissance` | 5 000 clés, croissance de la table, clés absentes proches |
| `strmap::cle_vide_et_unicode` | clé vide, accents, forme décomposée distincte de la précomposée |
| `varint::sauter_sans_decoder` | sauter n varints laisse le curseur où l'aurait laissé leur décodage ; tampon trop court → erreur |
| `incremental::interruption_pendant_une_passe_a_plusieurs_threads` | interruption au milieu d'une passe à 3 threads : rien de supprimé, index cohérent, la passe suivante termine |

**229 tests** au total (224 au jalon 8). Et, de bout en bout : l'index du banc écrit par
le jalon 9, compacté, est identique octet pour octet à celui du jalon 7.

---

## 10. Comment refaire les mesures

```powershell
cargo build --release -p indexfiles-bench
# Profil de l'analyse (textes gardés en mémoire : --every 8 pour 60 Mo)
target\release\indexfiles-bench analyze target\bench\synth --every 8
# Indexation, 1 et 3 threads (lancer deux fois : antivirus)
target\release\indexfiles-bench index target\bench\synth --index-dir target\bench\idx-synth --threads 3
target\release\indexfiles-bench index target\bench\synth --index-dir target\bench\idx-synth --threads 1
# Recherche
target\release\indexfiles-bench search --index-dir target\bench\idx-rust --suite rust
# Identité avec un autre index (compacter les deux, puis comparer les fichiers)
target\release\indexfiles-bench compact --index-dir target\bench\idx-synth
```

Pour comparer deux versions : compiler l'ancienne dans un autre dossier
(`CARGO_TARGET_DIR`), copier les deux binaires, et les **alterner**.
