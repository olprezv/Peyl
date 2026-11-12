# Jalon 3 : ce qui se passe, expliqué

Le jalon 3 ajoute trois choses à la recherche :

1. **le classement** : les résultats arrivent du plus pertinent au moins pertinent
   (BM25), au lieu d'être triés par chemin ;
2. **la phrase exacte** : `"théorème de Pythagore"` ne trouve que les documents où ces
   mots se suivent ;
3. **la tolérance aux fautes** : `fourrier` trouve `Fourier`.

Le **format disque n'a pas changé** (`VERSION` reste 1) : tout ce qu'il fallait y était
déjà depuis le jalon 2. Les fréquences et les positions sont dans les postings, la
longueur des documents dans la table des documents, et le vocabulaire est trié. Un index
créé au jalon 2 fonctionne tel quel.

---

## 1. En bref

```powershell
PS> indexfiles search "tri OR fourier" --scores
  2.957  notes\algorithmes.md  (ligne 1)
  2.121  notes\fourier_utf16.txt  (ligne 1)

PS> indexfiles search '\"théorème de Pythagore\"'
notes\ancien_windows1252.txt  (ligne 2)

PS> indexfiles search laplase
« laplase » : recherche approchée (racines proches : laplac)
...
```

**Les guillemets dans PowerShell.** Windows PowerShell 5.1 retire les guillemets à
l'intérieur d'un argument avant de le passer au programme : avec `'"tri fusion"'`, le
programme reçoit `tri fusion`, et la phrase devient un simple ET. Je l'ai vérifié. La
forme qui marche est **`'\"tri fusion\"'`** (vérifié aussi, avec PowerShell 5.1.26100).
PowerShell coupe alors la requête en deux arguments, et la CLI les recolle avec un
espace. Dans Git Bash ou cmd, `'"tri fusion"'` et `"\"tri fusion\""` fonctionnent
normalement.

Effet secondaire utile du recollage : `indexfiles search tri fusion`, sans guillemets,
équivaut à `search "tri fusion"`.

| Syntaxe | Sens |
|---|---|
| `"mots entre guillemets"` | phrase exacte (un guillemet non fermé englobe la fin) |
| `mot~` | recherche approchée **forcée**, même si le mot existe |
| un mot absent de l'index | recherche approchée **automatique**, annoncée par la CLI (jamais pour un mot nié, ni dans une phrase) |
| `-"une phrase"` | tout sauf cette phrase |
| `--scores` | affiche le score BM25 de chaque résultat |

Tout le reste (`AND`, `OR`, `NOT`, `-`, parenthèses) fonctionne comme avant.

---

## 2. Le trajet d'une recherche, maintenant

```text
"tri fusion" OR fourrier -brouillon
        │
        ▼  parser.rs : texte → arbre
Or[ Phrase("tri fusion"), And[ Word(fourrier), Not(Word(brouillon)) ] ]
        │
        ▼  plan.rs : chaque feuille est résolue UNE fois
feuille 0 : phrase   → documents, nombre d'occurrences, 1re position
feuille 1 : groupe   → termes {fouri (distance 1)}, documents
feuille 2 : groupe   → termes {brouillon}, documents       (sous un NOT)
        │
        ├─► boolean.rs : combine les listes → quels documents ?
        └─► rank.rs    : score BM25 + localisation → dans quel ordre, et où ?
```

Le changement d'architecture est l'étape **plan**. Avant, l'évaluation booléenne
cherchait les mots dans l'index, puis la localisation les cherchait une seconde fois.
Maintenant, chaque feuille est résolue une seule fois, et le résultat sert à toutes les
étapes suivantes. C'est indispensable pour la recherche approchée, qui parcourt tout le
vocabulaire : on ne veut pas la faire deux fois.

### Les structures (`query/plan.rs`)

```rust
struct GroupTerm { id: TermId, distance: u32 }      // 0 = correspondance exacte

struct Group {                    // UN token de requête
    terms: Vec<GroupTerm>,        // racine fr, racine en, clé sans accents, termes proches
    docs:  Vec<DocId>,            // union de leurs documents, triée
}

struct PhraseHits {               // une phrase, déjà cherchée
    docs:   Vec<DocId>,           // où elle apparaît
    counts: Vec<u32>,             // combien de fois (son « tf »)
    first:  Vec<u32>,             // position de sa 1re occurrence
}

enum Leaf { Group(Group), Phrase(PhraseHits) }

enum Approx { Off, Auto, Forced }  // quand chercher les termes proches d'un token

enum Node { Leaf(usize), And(Vec<Node>), Or(Vec<Node>), Not(Box<Node>), Empty }

struct Plan {
    root: Node,
    leaves: Vec<Leaf>,
    positive: Vec<bool>,          // la feuille i est-elle hors de toute négation ?
    corrections: Vec<Correction>, // mots cherchés de façon approchée
}
```

L'arbre ne contient que des **numéros** de feuilles, et les feuilles sont rangées à part
dans `leaves`. Le classement peut ainsi parcourir directement les feuilles positives,
sans redescendre l'arbre.

### Ce que l'index doit savoir faire (`IndexRead`)

Le trait gagne trois méthodes, implémentées en mémoire et sur disque. Chacune fait **un
seul passage** sur les postings d'un terme, comme `first_positions` au jalon 2 :

| Méthode | Pour quoi | Sur disque |
|---|---|---|
| `tfs(terme, docs)` | BM25 | ne lit que la partie « documents » ; les positions sont sautées sans être décodées |
| `positions_in(terme, docs)` | phrases | décode les positions des seuls documents demandés |
| `for_each_term(f)` | fautes de frappe | parcourt le vocabulaire **dans l'ordre alphabétique** |

Plus `avg_doc_len()`, la longueur moyenne des documents, calculée une seule fois à
l'ouverture du segment.

---

## 3. BM25 : le classement (`query/rank.rs`)

### La formule

```text
score(D) = Σ  idf(m) · tf·(k1 + 1) / (tf + k1·(1 − b + b·|D|/avgdl))
           m
idf(m)   = ln(1 + (N − df + 0.5) / (df + 0.5))           k1 = 1.2   b = 0.75
```

La somme porte sur les **feuilles positives** : chaque mot et chaque phrase hors de
toute négation. Un mot nié (`-brouillon`) filtre les documents, mais n'ajoute rien au
score.

| Morceau | Ce qu'il mesure | Effet |
|---|---|---|
| `tf` | occurrences du mot dans le document | plus il y en a, mieux c'est, mais **de moins en moins** : 10 occurrences ne valent pas 10 fois une seule (`k1` règle cette saturation) |
| `idf` | rareté du mot dans l'index (`df` = nombre de documents qui le contiennent, `N` = nombre total) | « Laplace » pèse plus que « cours » |
| `\|D\| / avgdl` | longueur du document comparée à la moyenne | un mot trouvé dans une note d'une page compte plus que le même mot noyé dans un livre (`b` règle cet effet) |

J'utilise la forme de l'idf de Lucene, `ln(1 + …)`, qui n'est **jamais négative**. Dans
la forme d'origine, un mot présent dans plus de la moitié des documents a un idf
négatif, et le trouver *fait baisser* le score.

### Un exemple calculé à la main

Trois documents, et la requête `signal` :

| Doc | Texte | Longueur | tf |
|---|---|---|---|
| A | `signal bruit` | 2 | 1 |
| B | `signal signal signal bruit` | 4 | 3 |
| C | `bruit bruit bruit bruit bruit bruit` | 6 | 0 |

- `N = 3`, `df = 2` (A et B), `avgdl = (2 + 4 + 6) / 3 = 4`.
- `idf = ln(1 + (3 − 2 + 0.5) / (2 + 0.5)) = ln(1.6) = 0.470`.
- A : `1 · 2.2 / (1 + 1.2 · (0.25 + 0.75 · 2/4)) = 2.2 / 1.75 = 1.257`, donc score
  `0.470 · 1.257 = 0.591`.
- B : `3 · 2.2 / (3 + 1.2 · (0.25 + 0.75 · 4/4)) = 6.6 / 4.2 = 1.571`, donc score
  `0.739`.

B passe devant A. Mais il a **trois fois** plus d'occurrences et n'obtient que 25 % de
score en plus : c'est la saturation. Un mot présent dans un seul des trois documents
aurait un idf de 0.981, soit le double.

### Le point subtil : un mot tapé = un seul terme

Un mot de requête correspond souvent à **plusieurs** termes de l'index : sa racine
française, sa racine anglaise, sa clé sans accents (`données` → `don`, `donne`). Si on
les additionnait comme des termes séparés, un mot qui a deux racines compterait double,
et chaque variante rare aurait son propre gros idf.

On traite donc le **groupe** comme un seul terme :
- `tf` = la somme des tf des termes du groupe dans le document ;
- `df` = le nombre de documents qui contiennent au moins un terme du groupe (la taille
  de l'union).

Le test `variantes_d_un_mot_comptees_une_fois` le vérifie : « les données » et « les
donnees » obtiennent exactement le même score pour la requête `données`.

### Une phrase compte comme un mot

Son `tf` est le nombre d'occurrences de la phrase entière dans le document, et son `df`
le nombre de documents où elle apparaît.

### Mêmes scores en mémoire et sur disque, au bit près

Les identifiants de termes ne sont pas les mêmes en mémoire (ordre d'apparition) et sur
disque (ordre alphabétique). Or une somme de nombres à virgule dépend de l'ordre des
additions : `(a + b) + c` n'est pas toujours égal à `a + (b + c)`. Pour éviter tout
écart :
- les tf d'un groupe sont additionnés **en entiers**, puis convertis une seule fois ;
- les feuilles sont additionnées dans l'ordre de la requête, qui est le même des deux
  côtés.

Le test `aller_retour_identique_a_la_memoire` compare les scores **bit à bit** (avec
`f64::to_bits`), sur 23 requêtes.

### Ordre final

Les résultats sont triés par score décroissant, puis par chemin en cas d'égalité, pour
que l'ordre ne change jamais d'une exécution à l'autre. Une requête purement négative
(`-brouillon`) donne un score de 0 partout, et donc l'ordre des chemins. Le tri se fait
dans `indexfiles-core`, et non dans la CLI : l'interface Tauri du jalon 6 en profitera
directement.

---

## 4. La phrase exacte

### Les écarts

À l'indexation, chaque token reçoit une position, **mots vides compris** : un mot vide
consomme une position sans être indexé (c'était prévu dès le jalon 1). La requête est
analysée de la même façon, et l'on garde pour chaque mot son **écart** avec le premier :

```text
requête   "le  théorème  de  Pythagore"
position    0     1       2      3
gardé           théorème        pythagore
écart              0               2          ← « le » au début : ignoré
```

Un document correspond s'il existe une position `p` telle que `theorem` est en `p` et
`pythagor` en `p + 2`.

### L'algorithme, en deux temps

1. **Intersection** des documents qui contiennent *tous* les mots. C'est la même fusion
   de listes que pour un `AND`, et elle élimine presque tout, sans décoder une seule
   position.
2. Pour ces candidats **seulement**, on décode les positions de chaque mot, en un passage
   par terme (`positions_in`). On parcourt ensuite les positions du premier mot, et pour
   chacune on vérifie les autres par recherche dichotomique dans leurs listes triées. On
   compte les occurrences (le tf de la phrase) et on retient la première (la
   localisation).

La page ou la ligne affichée est donc celle **de la phrase**, et non celle de la première
occurrence de son premier mot.

Une phrase peut passer d'une ligne à la suivante : les positions se suivent d'une ligne à
l'autre, c'est voulu (test `phrase_sur_deux_lignes`). C'est fréquent dans les PDF, où une
phrase est souvent coupée en fin de ligne.

### Deux limites, qui viennent de ce que l'index stocke

- **« Exacte » veut dire exacte après racinisation et suppression des accents.**
  `"calculer la moyenne"` trouve aussi « calculé la moyenne », et
  `"théorème de Pythagore"` trouve « théorèmes de Pythagore ». En pratique, c'est plutôt
  ce qu'on veut.
- **La place d'un mot vide accepte n'importe quel mot**, vide ou non. On vérifie
  seulement que `pythagor` est deux positions après `theorem` ; ce qui occupe la
  position du milieu n'est pas regardé, et l'index ne le saurait d'ailleurs pas. Donc
  `"théorème de Pythagore"` trouve aussi « théorème sur Pythagore », et même « théorème
  remarquable Pythagore » (test `place_du_mot_vide_accepte_n_importe_quel_mot`). Le
  corriger demanderait de stocker le texte des documents, ce qui ferait nettement
  grossir l'index.
- **Une phrase n'est jamais élargie aux fautes de frappe** : `"tri fussion"` ne trouve
  rien. Une phrase exacte doit rester exacte.

---

## 5. La tolérance aux fautes (`query/fuzzy.rs`)

### La distance

C'est le nombre minimal de modifications d'une lettre pour passer d'un mot à l'autre :
insertion, suppression, substitution, et **inversion de deux lettres voisines**. Avec
l'inversion, `lenght` → `length` coûte 1 et non 2. C'est la variante « OSA » (*optimal
string alignment*) de la distance de Damerau-Levenshtein.

### Quand elle s'active (choix A)

- **Automatiquement**, pour un mot qui ne correspond à **aucun** terme de l'index. Un mot
  qui existe n'est jamais « corrigé » : `signal` ne ramène pas `sigma`.
- **Sur demande**, avec `mot~`, même si le mot existe.
- **Jamais d'office pour un mot nié.** Sans cette règle, `signal -laplase` (faute de
  frappe, ou mot absent de tes fichiers) exclurait en silence tous les documents qui
  contiennent « laplace ». `-laplase~` reste possible si c'est vraiment voulu.
- **Jamais dans une phrase** (section 4).
- La CLI l'annonce : `« laplase » : recherche approchée (racines proches : laplac)`, ou
  `« convolutoin » : absent de l'index, et aucun terme proche`.

**Distance tolérée**, selon la longueur de **chaque forme** comparée (le mot tapé, ou
l'une de ses racines, voir plus bas) :

| Mot | Distance max | Pourquoi |
|---|---|---|
| 3 lettres ou moins, ou un nombre | 0 | à distance 1, `sin` serait proche de `sit`, `sic`, `son`, `sinh`… ; et `2024` ≠ `2025` |
| 4 à 7 lettres | 1 | |
| 8 lettres ou plus | 2 | |

Avec `mot~`, la distance est d'au moins 1.

**Seuls les plus proches.** Si des termes sont à distance 1, ceux à distance 2 sont
écartés. **Dans le score**, un terme à distance `d` est pénalisé : son poids vaut
`1 / (1 + d)`. Avec `laplace~`, le document qui contient vraiment « laplace » passe devant
celui qui contient « laplase ». On garde au plus **50** termes proches par mot.

### Le calcul ligne par ligne, c'est l'automate

La distance entre la requête `q` et un terme `t` se calcule dans un tableau. La case
`D[i][j]` est la distance entre les `i` premières lettres de `t` et les `j` premières de
`q` :

```text
            q:  ""  f  o  u  r  r  i  e  r
   t: ""         0  1  2  3  4  5  6  7  8
      f          1  0  1  2  3  4  5  6  7
      o          2  1  0  1  2  3  4  5  6
      u          3  2  1  0  1  2  3  4  5
      r          4  3  2  1  0  1  2  3  4
      i          5  4  3  2  1  1  1  2  3
      e          6  5  4  3  2  2  2  1  2
      r          7  6  5  4  3  2  3  2  1   ← distance(fourier, fourrier) = 1
```

Chaque ligne ne dépend que de la ligne précédente (et de celle d'avant, pour les
inversions) et d'**une** lettre du terme. Une ligne est donc l'**état** d'un automate qui
lit le terme lettre par lettre : c'est un automate de Levenshtein. On le *simule* ligne
par ligne au lieu de le construire d'avance, ce qui serait bien plus compliqué (méthode de
Schulz et Mihov), pour le même résultat.

### Pourquoi le vocabulaire trié rend ça rapide

Les termes sont lus dans l'ordre alphabétique, grâce à la table triée du jalon 2. Deux
optimisations en découlent.

**1. Préfixes partagés.** Deux termes voisins commencent souvent pareil :

```text
transfer     → calcule 8 lignes
transform    → garde les 6 lignes de « transf », en calcule 3
transformat  → garde les 9 lignes de « transform », en calcule 2
```

`Matcher` garde la pile des lignes du dernier terme. Pour le terme suivant, il compte les
lettres en commun, coupe la pile à cet endroit et ne calcule que la fin.

**2. Branches mortes.** Si **toutes** les valeurs d'une ligne dépassent la distance
maximale, aucune lettre ajoutée ne peut les faire redescendre. Tous les termes qui
commencent par ce préfixe sont alors rejetés **sans aucun calcul**. La ligne `i` commence
toujours par la valeur `i` : avec une distance de 2, une ligne ne peut donc pas mourir
avant la 3ᵉ lettre. Avec la requête `fourrier` :

```text
            q:  ""  f  o  u  r  r  i  e  r
      z          1  1  2  3  4  5  6  7  8    minimum 1 : vivante
      x          2  2  2  3  4  5  6  7  8    minimum 2 : vivante
      w          3  3  3  3  4  5  6  7  8    minimum 3 > 2 : MORTE
```

Tous les termes qui commencent par `zxw` sont sautés.

C'est vrai aussi avec les inversions. Une inversion part de la case `D[i − 2][j − 2]` et
coûte 1. Mais une simple substitution depuis cette même case, qui coûte au plus 1,
aurait déjà laissé une valeur aussi petite dans la ligne `i − 1`, et cette ligne serait
donc vivante.

**3. Filtre sur la longueur**, avant tout calcul : si la longueur diffère de plus de la
distance maximale, c'est perdu d'avance.

Le résultat **ne dépend pas de l'ordre** des termes : l'ordre alphabétique ne fait que
réutiliser plus de lignes. L'index en mémoire, dont le vocabulaire est une `HashMap` dans
le désordre, passe donc par le même code. Les termes trouvés sont ensuite triés par
(distance, texte), ce qui donne le même résultat en mémoire et sur disque.

Les comparaisons se font lettre par lettre (`char`), et non octet par octet : `é` fait
deux octets en UTF-8, mais compte pour une seule lettre.

### Contre quoi on compare : le mot, ses racines, ses clés sans accents

Le vocabulaire contient des **racines** (`fouri`), pas des mots (`fourier`). On compare
donc chaque terme à toutes les formes du mot tapé : le mot lui-même, ses racines
française et anglaise, ses clés sans accents. On garde la plus petite distance. Il y a
un automate par forme, et tous lisent le vocabulaire **en un seul parcours**.

Chaque automate a **son propre seuil**, calculé sur la longueur de sa forme. `fourrier`
(8 lettres) tolère 2 erreurs, mais sa racine `fourri` (6 lettres) n'en tolère qu'une.
Sinon, `fourri` à distance 2 ramènerait `four`, `pourri`, `nourri`…

### Ce que j'ai mesuré

**Avant de coder**, pour 22 fautes réalistes, j'ai comparé la racine de la faute à la
racine du bon mot. 21 étaient à distance 0, 1 ou 2, et une seule à distance 3
(`convergance`, car le raciniseur fait de `convergence` la racine `convergent`).

**Après avoir codé**, j'ai mesuré la **précision**, c'est-à-dire le bruit. J'ai construit
un index réaliste avec les 64 000 mots des listes Snowball (39 208 termes, français et
anglais), plus un document cible qui contient les 22 bons mots. Pour chaque faute, j'ai
compté les termes ramenés, et vérifié que la cible était trouvée.

| Version | Termes ramenés (22 fautes) | Exemples de bruit | Cible trouvée |
|---|---|---|---|
| première version : seuil sur le mot tapé, toutes les distances | **120** | `gradiant` → 50 termes, `dervivée` → 23, `recurssion` → 8 | — |
| version finale : seuil par forme, seuls les plus proches | **40** | `gradiant` → 8 (`grad`, `grade`, `gradient`, `radiant`…), `vectuer` → 5 | **19 / 22** |

Les trois ratés de la version finale :
- `fourrier` : c'est **un vrai mot français** (le fourrier, sous-officier), présent dans
  le vocabulaire. Il est donc trouvé exactement, sans recherche approchée. C'est la
  conséquence du choix A ; `fourrier~` force la recherche approchée.
- `convergance` : la faute tombe dans le suffixe, et la racinisation l'aggrave (voir
  plus haut).
- `probabilté` : `probabilit` est à distance 1, donc la cible `probabl`, à distance 2,
  est écartée par la règle « seuls les plus proches ». C'est le prix de la division du
  bruit par trois.

J'ai trouvé un autre raté en essayant : `convolutoin`. La racine de `convolution` est
`convolu` (Snowball retire `-tion`), et `convolutoin` n'a pas de suffixe reconnu, donc il
reste à distance 4. **La racinisation et la tolérance aux fautes se gênent quand la faute
tombe dans le suffixe.** Le corriger demanderait de garder aussi les mots entiers dans un
second vocabulaire, ce qui ferait grossir l'index (de combien : à mesurer). C'est à
rediscuter au jalon 7.

### Performance

Sur un index de test de **297 000 termes** (200 fichiers de mots aléatoires), en release :

| Requête | Temps de recherche |
|---|---|
| `fourier` (exact) | 0,12 ms |
| `fourrier` (approché) | 25 ms |
| `"transformée signal"` (phrase) | 0,12 ms |

Les 25 ms de la recherche approchée restent de l'ordre du chargement de l'index (22 ms).
Ce qu'il reste à gagner, pour le jalon 7 : une allocation par ligne de l'automate, et le
décodage complet de chaque terme du vocabulaire.

---

## 6. Le parseur

```text
atom := MOT | MOT~ | "PHRASE" | ( or )
```

- Un `"` ouvre une phrase qui va jusqu'au `"` suivant, ou jusqu'à la fin si le guillemet
  n'est pas fermé. Dans une phrase, `OR`, `(` ou `-` sont des mots ordinaires.
- `-"…"` nie une phrase.
- Un mot terminé par `~` (un ou plusieurs) force la recherche approchée ; un `~` isolé est
  ignoré.

---

## 7. Les tests ajoutés (115 au total, tous verts)

| Test | Ce qu'il vérifie |
|---|---|
| `automate_identique_au_calcul_naif` | sur 200 requêtes × 60 termes aléatoires (avec `é` et `ω`), triés **ou** dans le désordre, l'automate donne exactement la distance du calcul naïf |
| `distances_connues`, `seuils`, `automate_sur_un_vocabulaire_trie` | inversions, lettres accentuées, seuils par longueur |
| `bm25_frequence_rarete_longueur` | tf plus élevé devant, document court devant long, mot rare en tête |
| `variantes_d_un_mot_comptees_une_fois` | deux variantes d'un mot ne comptent pas double |
| `negation_seule_triee_par_chemin`, `mot_nie_ne_compte_pas_dans_le_score` | les mots niés n'influencent pas le classement |
| `phrase_exacte` | ordre, écart, mot vide, flexion, négation de phrase, phrase d'un mot, phrase de mots vides |
| `phrase_localisee_et_comptee`, `phrase_sur_deux_lignes` | localisation sur la phrase, tf de phrase, phrase sur deux lignes |
| `faute_de_frappe_automatique`, `tilde_force_l_approche_et_penalise` | déclenchement automatique, mots courts, pénalité dans le score |
| `mot_nie_jamais_elargi_d_office`, `phrase_jamais_approchee` | pas de recherche approchée sous une négation, ni dans une phrase |
| `seuls_les_termes_les_plus_proches`, `seuil_par_forme` | les deux règles anti-bruit |
| `place_du_mot_vide_accepte_n_importe_quel_mot` | fige la limite des phrases (section 4) |
| `phrases`, `tilde_force_l_approche` (parseur) | guillemets, guillemet non fermé, `~` |
| `phrase_garde_les_ecarts` (analyse) | écarts, mots vides, élisions (`l'algorithme`) |
| `jalon3_phrase_classement_fautes` (corpus) | sur les vrais fichiers : PDF, UTF-16, Windows-1252 |
| `aller_retour_identique_a_la_memoire` (étendu) | 8 requêtes de plus ; scores comparés **bit à bit**, et corrections identiques |
| `postings_identiques_terme_par_terme` (étendu) | `tfs` et `positions_in` identiques pour chaque terme ; vocabulaire disque trié |
| `corruption_masquee_ne_fait_jamais_paniquer` (étendu) | phrases et recherche approchée sur un segment abîmé : jamais de panique |

---

## 8. Comment l'essayer

```powershell
cd D:\Code\IndexFiles
cargo test --workspace
cargo build --release
.\target\release\indexfiles.exe index "C:\chemin\vers\tes\cours"
.\target\release\indexfiles.exe search "transformée fourier" --scores
.\target\release\indexfiles.exe search '\"série de Fourier\"'
.\target\release\indexfiles.exe search laplase
.\target\release\indexfiles.exe search "laplace~ -brouillon"
```

Dans PowerShell 5.1, une phrase s'écrit `'\"…\"'` (section 1).

---

## 9. Limites connues

- **La faute dans le suffixe** (`convolutoin`, `convergance`) n'est pas retrouvée : voir
  section 5.
- **Les suggestions affichées sont des racines** (`laplac`), pas des mots : l'index ne
  garde pas les mots d'origine.
- **Un mot mal tapé qui est aussi un vrai mot** (`fourrier`) n'est pas corrigé
  d'office : il faut `fourrier~`.
- **La place d'un mot vide dans une phrase accepte n'importe quel mot** : voir section 4.
- **Pas de recherche approchée dans un mot composé tapé avec un trait d'union**, au-delà
  du traitement mot par mot : `calcul-diferentiel` corrige chaque moitié séparément, et
  c'est tout.
- **Tous les résultats sont classés**, puis seulement les N premiers sont affichés. Pour
  20 000 fichiers, il faudra garder seulement les k meilleurs pendant le calcul (un tas)
  et sauter les documents qui ne peuvent pas entrer dans le top (WAND) : jalon 7.

## 10. Suite : jalon 4

**DOCX, PPTX, OCR.**
- **DOCX et PPTX** sont des archives ZIP qui contiennent du XML. Il faut une crate de
  lecture ZIP, avec une limite de taille décompressée contre les bombes ZIP, et une
  lecture XML sans entités externes. Ces dépendances sont autorisées, puisqu'elles
  lisent des formats de fichiers, mais je te les ferai valider avant de les ajouter. Une
  diapositive deviendra une unité de localisation (`UnitKind::Slide`, qui demandera un
  changement de `VERSION`).
- **OCR** : il reste à choisir entre `tesseract.exe` en sous-processus (ma préférence),
  l'OCR intégré à Windows, ou Tesseract lié en C. Pour les PDF scannés, il faut aussi
  rendre les pages en images (pdfium).

Pour ton projet d'**explorateur de fichiers** : le moteur y est prêt. Le classement est
calculé dans `indexfiles-core`, et chaque document garde déjà sa taille, sa date et sa
localisation. L'explorateur prendra forme surtout aux jalons 5 (watcher, index tenu à
jour en continu) et 6 (interface Tauri). Je pourrai te proposer d'en élargir le
périmètre à ce moment-là.
