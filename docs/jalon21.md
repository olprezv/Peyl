# Jalon 21 : le catalogue des noms écrit sur le disque

Demande de Norl-Launc (`D:\Code\Norl-Launc\docs\demande-indexfiles-catalogue.md`, option
**b** de son jalon 0). Norl-Launc remplace la fenêtre de recherche rapide d'IndexFiles. Il
doit retrouver, comme elle, **tous** les fichiers et dossiers par leur nom. Le `Catalog` du
jalon 17 (`core/src/query/names.rs`) n'existait qu'en mémoire, dans le processus de
l'application. Désormais :

- l'application **écrit** son catalogue dans le dossier d'index (`noms.ixn`) ;
- `indexfiles-core` fournit le **lecteur** (`store::catalog::CatalogFile`), compact, qui
  donne les mêmes résultats que `Catalog::search`.

Ce jalon ne couvre que le catalogue. Les autres pistes de jalon 21 notées dans
`docs/A_FAIRE.md` restent en attente de l'auteur : recherche par nom sur tous les lecteurs,
OCR proposé quand il y a des scans, vérification du classement sur 3 ou 4 recherches ratées.

Branche `jalon21`, fusionnée dans `main`. Rien n'est poussé.

| Partie | Fichiers | Section |
|---|---|---|
| Format, écriture, lecteur | `core/src/store/catalog.rs` (nouveau) | 1 à 4 |
| Accès au catalogue en mémoire | `core/src/query/names.rs` | 3 |
| Fichiers connus de l'index | `core/src/store/location.rs`, `crates/app/installer-hooks.nsh` | 5 |
| Écriture regroupée dans l'application | `crates/app/src/engine.rs` (`NameSaver`) | 4 |
| Mesures | `crates/bench/src/main.rs` (`names`) | 6 |

Le format des segments et celui du `MANIFEST` ne changent pas, et aucune dépendance n'est
ajoutée. Rien ne change non plus de façon visible dans l'application.

---

## 1. Une forme compacte

### 1.1 Pourquoi

Le `Catalog` en mémoire garde, pour chaque entrée, un `PathBuf` complet, une clé de
recherche (`Box<str>`), la taille et la date. Chaque entrée coûte donc deux allocations,
et le chemin du dossier parent est répété dans chacun de ses fichiers. Mesuré sur `D:\` :
**+65 Mo pour 228 150 entrées, soit environ 300 octets par entrée**. Norl-Launc doit
rester sous 80 Mo au repos, WebView2 compris (61 Mo à son jalon 1) : il lui faut une
forme bien plus petite.

### 1.2 L'arbre en colonnes

Chaque entrée garde **l'indice de son dossier parent et son nom seul**. Les valeurs sont
rangées en colonnes (un `Vec` par champ), sans aucune allocation par entrée :

| Colonne | Par entrée | Contenu |
|---|---:|---|
| `parents` | 4 octets | bit 31 : dossier ; bit 30 : le parent est une base ; bits 0 à 29 : numéro du parent |
| `name_ends` | 4 octets | fin du nom dans `names`, un seul grand tampon UTF-8 |
| `sizes` | 8 octets | taille (0 pour un dossier) |
| `mtimes` | 8 octets | date de modification, en nanosecondes depuis 1970 |

Cela fait **24 octets plus le nom**. Le début d'un nom est la fin du précédent.

Le bit « dossier » est rangé dans `parents`, parce que la taille ne suffit pas à le
déduire : un dossier et un fichier vide valent tous deux 0.

### 1.3 Les clés de recherche, seulement quand il le faut

La recherche compare les mots tapés à une **clé** : le nom en minuscules, sans accents. Pour
un nom ASCII, la clé n'est que le nom en minuscules. Le lecteur la refait donc à la volée,
dans un tampon réutilisé (`make_ascii_lowercase`, sans allocation). Seuls les noms **non
ASCII** gardent leur clé, dans une petite table à part :

- `keyed` : numéros des entrées, croissants ;
- `key_ends` : fins des clés ;
- `keys` : un seul tampon.

La recherche parcourt les entrées dans l'ordre et avance un curseur dans `keyed` : aucune
recherche dichotomique n'est nécessaire.

La clé ne se recalcule pas à partir du nom affiché. Elle est copiée telle que le
`Catalog` l'a faite, ce qui compte pour deux raisons :

- le rang dépend de la **longueur de la clé** (`chars().count()`) ;
- un nom décomposé (`E` suivi de l'accent combinant U+0301) donne une clé plus courte
  que son nom.

### 1.4 Les bases

Une **base** est un dossier dont le contenu est dans le catalogue sans que le dossier y
soit lui-même. Il y en a de deux sortes :

- les dossiers indexés (les premières bases, `roots`) ;
- plus rarement, le parent d'une entrée que le watcher a ajoutée sans son dossier. Le
  chemin reconstruit reste alors exact.

Elles sont gardées sous forme de chemins complets.

### 1.5 Les noms qui ne sont pas de l'Unicode

Sous Windows, un nom peut contenir de l'UTF-16 mal formé (une demi-paire isolée). Un tel
nom passe en UTF-8 avec perte (`U+FFFD`), et un chemin reconstruit de cette façon ne
mènerait nulle part. Ces noms (et toutes les bases) sont donc aussi gardés sous leur
**forme native** : UTF-16LE sous Windows, octets bruts ailleurs. Ils vont dans la table
`raw` (numéros, fins, octets), que le chemin reconstruit utilise. Le code `unsafe` restant
interdit dans `indexfiles-core`, on passe par `OsStringExt::from_wide` et
`OsStrExt::encode_wide`. Le test : `nom_non_unicode`.

### 1.6 Le chemin, seulement pour les résultats

`path_into` remonte la chaîne des parents jusqu'à une base, puis empile les noms. Le lecteur
ne reconstruit un chemin que dans trois cas :

- pour les résultats renvoyés ;
- pour les filtres `dans:` et `-dans:`, qui lisent les dossiers parents ;
- pour une recherche limitée à un dossier.

Les tampons de ces reconstructions sont réutilisés d'une entrée à l'autre.

---

## 2. Le format `noms.ixn` (version 1)

Petit-boutiste. L'en-tête fait 72 octets :

```text
 0  magie                 8 o   "IFNOMS\0\x1a"
 8  version               u32   store::catalog::VERSION (1)
12  drapeaux              u32   bit 0 : parcours complet ; bit 1 : noms natifs en UTF-16
16  génération            u64   +1 à chaque écriture
24  écrit le              u64   ns depuis 1970
32  entrées               u32
36  racines               u32   les premières bases
40  bases                 u32
44  octets des bases      u32
48  octets des noms       u32
52  clés                  u32   (noms non ASCII)
56  octets des clés       u32
60  noms natifs           u32
64  octets des noms natifs u32
68  réservé               u32
```

Suivent les sections, dans cet ordre :

1. les bases, chacune sous la forme « longueur u32 + chemin natif » ;
2. `parents`, `name_ends`, `sizes` et `mtimes` ;
3. `names` ;
4. les clés : numéros, fins, texte ;
5. les noms natifs : numéros, fins, octets ;
6. enfin le **CRC-32** de tout ce qui précède.

La version a sa propre constante `VERSION` (`store/catalog.rs`), comme les segments et le
`MANIFEST`. Un lecteur d'une autre version refuse le fichier par une erreur
`StoreError::UnsupportedVersion { what: "catalogue des noms", .. }`, jamais par une
panique.

Le message de cette erreur ne dit pas de relancer l'indexation, comme celui des segments :
il dit que « IndexFiles et ce programme ne sont pas de la même version ».

---

## 3. Les mêmes résultats que le catalogue en mémoire

L'exigence 2 de la demande est garantie par construction, puis vérifiée par des tests.

- **Même ordre.** Les entrées sont écrites dans l'ordre du `Catalog`, c'est-à-dire triées
  par chemin, composant par composant. Un dossier précède donc son contenu (son parent a
  toujours un numéro plus petit), et départager deux résultats par leur chemin revient à
  les départager par leur **numéro**. Le tri du lecteur porte sur `(commence par le
  premier mot, longueur de la clé, fichier après dossier, numéro)`, exactement l'ordre de
  `Catalog::search`.
- **Même rang.** `NameQuery` (rendue `pub(crate)`) est utilisée telle quelle : même
  analyse de la requête, même `rank` sur la même clé.
- **Mêmes prédicats.** La portée (`in_scope(chemin, dossier) && chemin != dossier`),
  « `type:` et `taille:` écartent les dossiers » et `Filters::matches_file` sont évalués par
  le même code, sur le chemin reconstruit. Les cas limites sont donc identiques par
  construction :
  - une portée dans une autre casse ;
  - une barre oblique finale ;
  - une portée au-dessus des dossiers indexés (`D:\`) ;
  - un `dans:` qui trouve son mot dans le nom du dossier indexé lui-même.

  Seule exception, sans effet sur le résultat : sans `dans:` ni portée, les filtres ne
  lisent que l'extension, la taille et la date. Le lecteur leur passe alors le nom seul,
  ce qui évite de reconstruire le chemin.

Les tests (`core/src/store/catalog.rs`) :

- `memes_resultats_que_le_catalogue_en_memoire` compare `(Vec<Named>, total)`, dates et
  tailles comprises, sur **31 requêtes × 13 portées × 2 limites**. Le catalogue de test
  contient :
  - deux racines ;
  - la casse, des accents composés et décomposés (NFD) ;
  - un dossier et un fichier de même rang ;
  - une entrée orpheline ;
  - les noms `.gitignore` et `point.`, un nom sans extension ;
  - tous les filtres (`type:`, `-type:`, `taille:`, `-taille:`, `modifié:`, `dans:`,
    `-dans:`) ;
  - des portées : racine, sous-dossier, fichier, dossier absent, lecteur entier, autre
    casse, `\` final.

  Quelques résultats y sont aussi vérifiés à la main, pour qu'une erreur commune aux deux
  recherches ne passe pas.
- `memes_resultats_sur_un_vrai_dossier_tenu_a_jour` fait le même contrôle sur un vrai
  dossier parcouru, puis modifié par `collect`/`apply`.
- Le banc d'essai compare aussi les deux recherches sur tout `D:\` (section 6) : aucune
  différence.

---

## 4. Écriture

### 4.1 Le fichier

`CatalogImage::save` :

1. lit la génération du fichier actuel (l'en-tête seulement) et l'augmente de 1. Si le
   fichier est absent ou illisible, la génération repart à 1. Norl-Launc doit donc comparer
   avec `!=`, pas avec `>` ;
2. écrit `noms.ixn.tmp`, puis le force sur le disque (`fsync`) ;
3. le **renomme** par-dessus `noms.ixn`, en réessayant pendant au plus une seconde si un
   lecteur l'ouvre à cet instant (`with_retry`, comme pour le `MANIFEST`).

Un lecteur voit donc l'ancien fichier ou le nouveau, jamais un fichier à moitié écrit. Un
verrou interne au processus empêche deux écritures simultanées de se partager le fichier
temporaire, par exemple un ancien thread qui finit pendant que le nouveau commence. Un
seul processus écrit : celui qui tient le verrou de l'index.

**Faut-il des générations de fichiers** (`noms_00000012.ixn` plus un pointeur) ? Non. Le
lecteur ouvre le fichier en partage complet (suppression comprise), le **lit en entier puis
le referme** aussitôt, sans `mmap`. Rien ne l'empêche donc d'être remplacé. Deux tests le
montrent :

- `remplacement_pendant_une_lecture` remplace le fichier pendant qu'un descripteur ouvert
  comme celui du lecteur le tient ;
- le même test enchaîne 30 écritures pendant des lectures en boucle, sans aucune erreur.

### 4.2 Sans tenir le verrou du catalogue

L'écriture se fait en deux temps :

- `Catalog::image()` encode le catalogue en octets. Il le fait sous le verrou **en
  lecture** : les recherches, qui lisent aussi, continuent ; seul le watcher attend pour
  appliquer ses changements. Sur `D:\`, cela prend 116 à 143 ms.
- `CatalogImage::save` écrit ensuite le fichier, **hors du verrou** (15 ms).

L'instantané est donc l'encodage lui-même. Une copie du catalogue (`clone`) aurait coûté
65 Mo de plus sur le portable.

`Catalog::save(dir)` fait les deux d'un coup, pour un usage simple.

### 4.3 Quand (application)

`NameSaver` (`crates/app/src/engine.rs`) est un thread à **priorité basse**
(`watch::background_thread`). Il est lancé par le thread de surveillance :

- **juste après le parcours initial** : première écriture, sans attendre ;
- après chaque changement vu par le watcher (`Synced` avec des chemins, ou `rescan`), avec
  des écritures **regroupées** : au plus une par minute (`NAMES_SAVE_EVERY`) ;
- **à l'arrêt** (« Quitter », changement de réglages) : une dernière écriture, si quelque
  chose a changé depuis la précédente. Elle tient dans le délai d'arrêt du thread de
  surveillance (5 s).

Chaque `NameSaver` reçoit un numéro, par dossier d'index. Un ancien `NameSaver` (index
rouvert avec d'autres dossiers, thread arrêté en retard) n'écrit plus dès qu'un nouveau
existe : il ne peut pas remplacer le catalogue des nouveaux dossiers par celui des anciens.

Seul le mode **écrivain** écrit le catalogue. En lecture seule, un autre programme (un
`indexfiles watch`) tient le verrou du dossier d'index : l'application n'y écrit rien. Le
CLI n'écrit pas de catalogue non plus, car il n'en construit pas.

Un échec d'écriture (disque plein…) ne se voit pas dans l'application. Avec
`INDEXFILES_TRACE=1`, il est noté sur stderr, ainsi que chaque écriture réussie. La
recherche d'IndexFiles n'en dépend pas, et l'écriture suivante réessaie.

### 4.4 Fraîcheur

Quand IndexFiles est fermé, le fichier garde le dernier état connu. Le lecteur expose :

- `is_complete()` : faux si le parcours a atteint la borne de deux millions d'entrées ;
- `written_at()` : le moment de l'instantané ;
- `generation()`.

Norl-Launc vérifie qu'un fichier existe encore avant de l'ouvrir (exigence 7) : le
catalogue peut avoir jusqu'à une minute de retard, et davantage si l'application est
fermée.

---

## 5. Lecture

`CatalogFile::open(index_dir)` :

1. ouvre le fichier en partage complet (réessayé quelques instants, comme les segments) ;
2. lit l'en-tête : magie, puis version, puis cohérence des nombres ;
3. vérifie que **la taille annoncée par l'en-tête égale celle du fichier**, avant toute
   allocation. Un en-tête faux ne peut donc pas faire allouer des gigaoctets ;
4. lit chaque section **directement dans sa colonne**, par morceaux de 64 Ko, en calculant
   le CRC au passage. La mémoire de pointe reste celle du lecteur, sans copie du fichier ;
5. compare le CRC, puis vérifie tout ce dont dépend la lecture. Un CRC juste ne prouve
   pas que l'écrivain était correct ; le lecteur vérifie donc aussi :
   - chaque parent a un numéro **plus petit** que son entrée et est un dossier, ou bien est
     une base existante (la remontée des parents se termine toujours) ;
   - les fins de noms et de clés sont croissantes, sur des limites de caractères UTF-8 ;
   - les numéros de clés et de noms natifs sont strictement croissants ;
6. referme le fichier.

Erreurs possibles :

- `StoreError::Io` : `NotFound` si IndexFiles n'a pas encore écrit le catalogue ;
- `UnsupportedVersion` ;
- `Corrupt` : fichier tronqué, trop long, octet changé, arbre incohérent, autre système.

Aucune ne fait paniquer : `fichier_abime_refuse_sans_panique` change un octet à huit
endroits, tronque le fichier, l'allonge, change la version, et forge un arbre faux avec un
CRC recalculé.

Autres fonctions :

- `read_generation(index_dir)` ne lit que l'en-tête. Elle permet de savoir s'il faut
  rouvrir, pour le prix d'une petite lecture ;
- `CatalogFile::open_default()` lit le catalogue du dossier d'index par défaut
  (`store::default_index_dir()`). C'est la même fonction que l'application et le CLI : elle
  suit `emplacement-index.txt` si l'index a été déplacé. Elle **ignore** en revanche
  `INDEXFILES_DATA_DIR` : une application lancée pour un essai avec cette variable écrit
  ailleurs, et Norl-Launc ne le voit pas, ce qui est voulu.

---

## 6. Mesures (section 5 de la demande)

Les mesures ont été faites le 2026-11-30 sur ce portable, application installée fermée.
Le catalogue réel de l'utilisateur couvre `D:\` (`settings.json` : `roots: ["D:\\"]`, avec
les exclusions par défaut). Le dossier d'index utilisé est temporaire
(`target/bench/noms-d`), pour ne pas toucher l'index réel. Commandes :

```
cargo build --release -p indexfiles-bench
target\release\indexfiles-bench names D:\ --index-dir target\bench\noms-d --runs 5
target\release\indexfiles-bench names --index-dir target\bench\noms-d --runs 5 --open-only
```

| Mesure | Valeur |
|---|---|
| Entrées du catalogue (`D:\`, exclusions comprises) | **228 150** (parcours complet ; 228 151 aux mesures suivantes) |
| Parcours de `D:\` | 4,7 s à froid, 1,5 s ensuite |
| Catalogue en mémoire (`Catalog`, pour comparer) | +65 Mo, soit environ 300 octets par entrée |
| Taille de `noms.ixn` | **10,7 Mo**, soit 46,8 octets par entrée |
| Temps d'écriture | **131 à 158 ms**, dont 116 à 143 ms d'encodage sous le verrou en lecture |
| Ouverture du lecteur (processus neuf) | **8,5 à 8,7 ms** |
| Mémoire du lecteur | tampons 10,2 Mo ; mémoire privée du processus **+10,3 Mo** |
| Par entrée, mesuré sur `D:\` | 46,8 octets, dont 22,8 de noms : **24,0 hors noms** (objectif : ≤ 30) |

Recherche, **dans un même processus** (médiane de 7, sans portée, 50 résultats au plus ;
deux exécutions, écart de 1 ms au plus entre elles) :

| Requête | Résultats | Lecteur | Catalogue en mémoire |
|---|---:|---:|---:|
| `td3` | 5 | 5,5 ms | 4,5 ms |
| `cours` | 51 | 5,9 ms | 4,7 ms |
| `a` | 148 191 | 13,6 ms | 211 ms |
| `pdf type:pdf` | 268 | 5,3 ms | 17,0 ms |
| `rapport dans:documents` | 0 | 5,9 ms | 106 ms |
| `zzzz` | 0 | 7,4 ms | 6,5 ms |

Le lecteur seul, dans un processus neuf (`--open-only`) : 5,5, 5,6, 13,8, 5,3, 6,2 et
7,4 ms pour les mêmes requêtes.

Les résultats sont identiques sur toutes ces requêtes. Quand il y a **peu de
résultats**, le lecteur est un peu plus lent (environ 1 ms sur 5) : il refait en
minuscules chaque nom ASCII, que le catalogue en mémoire garde tout prêt. Quand il y en
a **beaucoup**, ou avec un filtre, il est bien plus rapide, pour deux raisons :

- il trie par numéro, alors que le catalogue en mémoire compare des chemins ;
- pour `type:` et `dans:`, il ne regarde les filtres (et, pour `dans:`, ne reconstruit le
  chemin) que pour les noms qui répondent déjà aux mots ; le catalogue en mémoire teste
  les filtres avant les mots.

**Pour le jalon 4 de Norl-Launc.** Garder le lecteur ouvert coûte environ 10 Mo, et le
rouvrir 8,5 ms. Avec WebView2 à 61 Mo, garder le lecteur ouvert en permanence le mènerait
à environ 71 Mo : sous les 80 Mo, mais avec peu de marge si `D:\` grandit (environ 47 Mo
par million d'entrées). La deuxième option paraît donc la meilleure :

- **ouvrir à la première recherche** ;
- garder le lecteur pendant que la fenêtre est affichée ;
- le relâcher après une minute d'inactivité ;
- appeler `read_generation` à chaque affichage (une lecture de 72 octets), et rouvrir si
  le numéro a changé.

---

## 7. Utilisation depuis Norl-Launc

```rust
use indexfiles_core::store::catalog::{self, CatalogFile};
use indexfiles_core::store::{self, StoreError};

let dir = store::default_index_dir();
let names = match CatalogFile::open(&dir) {
    Ok(names) => names,
    Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
        // IndexFiles n'a pas encore écrit son catalogue.
        return;
    }
    Err(e) => {
        // Abîmé ou d'une autre version : le dire, ne pas paniquer.
        eprintln!("{e}");
        return;
    }
};
let (hits, total) = names.search("td3 type:pdf", None, 20);
for hit in &hits {
    if hit.path.exists() { /* afficher hit.path, hit.is_dir, hit.stamp */ }
}
// Plus tard : rouvrir seulement si le fichier a changé.
if catalog::read_generation(&dir).ok() != Some(names.generation()) { /* rouvrir */ }
```

`search` renvoie des `query::names::Named`, le même type que `Catalog::search`.

---

## 8. Fichiers connus de l'index

`noms.ixn` et `noms.ixn.tmp` font partie des fichiers que l'index crée :

- **déplacement de l'index** (jalon 18, `store/location.rs`) : ils sont copiés avec le
  reste, puis retirés de l'ancien dossier. Sinon, ils seraient restés en arrière et le
  dossier n'aurait pas été supprimé. Le test `deplacer_puis_revenir` le vérifie ;
- **désinstallation** (`installer-hooks.nsh`) : ils sont supprimés d'un index déplacé.
  Sans cela, le `RmDir` final échouait sans rien dire ;
- le schéma des fichiers en tête de `store/mod.rs` les mentionne.

---

## 9. Limites et suites possibles

- **L'application garde son propre catalogue en mémoire** (+65 Mo pour `D:\`). Elle
  pourrait chercher dans la forme compacte (+10 Mo) et ne garder en mémoire que les
  changements récents. Ce n'était pas demandé (aucun changement visible) : c'est une piste
  pour un jalon de mémoire.
- Le CLI `watch` et le mode lecture seule n'écrivent pas de catalogue (section 4.3).
- Un nom de fichier vide (un chemin sans `file_name`, impossible pour une entrée du
  parcours) ne serait pas reconstruit à l'identique.
- Le fichier est propre à son système : un catalogue écrit sous Windows (noms natifs en
  UTF-16) est refusé ailleurs, proprement.

---

## 10. Comment tester

1. `cargo test --workspace` : les tests du catalogue sont dans `core/src/store/catalog.rs`
   (7 tests) et `crates/app/src/engine.rs` (`catalogue_des_noms_sur_le_disque` : écrit
   après le parcours, réécrit à l'arrêt avec un fichier ajouté entre-temps).
2. Banc d'essai : les commandes de la section 6, sur un dossier de votre choix et un
   `--index-dir` temporaire. La ligne `** DIFFÉRENT **` apparaîtrait si les deux recherches
   divergeaient.
3. Dans l'application réinstallée : après le démarrage (le parcours de `D:\`, quelques
   secondes), `noms.ixn` apparaît dans `%LOCALAPPDATA%\IndexFiles\index`, ou dans
   l'emplacement choisi. Il est réécrit au plus une minute après un changement, puis à la
   fermeture par « Quitter ». Avec `INDEXFILES_TRACE=1`, chaque écriture est notée.

---

## 11. Plan du jalon suivant

Toujours en attente de l'auteur, comme le note `docs/A_FAIRE.md` :

- le **design à reprendre en partie** : quelles parties, puis maquettes avant le code ;
- la **recherche à améliorer** (« ça ne trouve quasiment rien ») : 3 ou 4 recherches
  ratées (requête tapée et fichier attendu), puis vérification du classement et de
  l'analyse. L'index réel couvre désormais `D:\` ;
- côté Norl-Launc, son jalon 4 peut maintenant lire ce catalogue.

Après cela, les contrôles de qualité de `PISTES.md` : CI GitHub, `cargo-deny`, tests sur
données abîmées.
