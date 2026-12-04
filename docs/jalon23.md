# Jalon 23 : CI, essais au hasard, catalogue compact en mémoire, suites du jalon 22

Demandé le 2026-12-03, après la réinstallation qui a validé le jalon 22 (« les vues me
vont »). L'auteur a pris **toutes** les pistes proposées (« je pense faire le 3 en
entier »), avec ces réponses :

- CI : « légère + Windows au besoin » (Linux à chaque envoi, Windows à la main ou chaque
  semaine) ; envoyer sur GitHub est permis.
- Tests de l'index au hasard : oui, **générateur maison** (pas de `proptest`).
- Robot qui pilote la vraie fenêtre (WebDriver) : non.
- `cargo-deny` : non (« je vois pas ce que ça apporterait »).
- L'étude de marché ne fait pas partie du travail.

## 1. Ce qui a changé

| Où | Quoi |
|---|---|
| `.github/workflows/ci.yml` | trois tâches : Linux, interface, Windows (section 2) |
| tests `#[cfg(windows)]` | ce qui dépend de `C:\`, de la Corbeille, de `CopyFileExW`, du watcher |
| `core/src/store/roundtrip.rs` | allers-retours tirés au hasard : varints, segments, vocabulaire (section 3) |
| `core/tests/corrupt_files.rs` | PDF, DOCX, PPTX abîmés au hasard (section 4) |
| `core/src/extract/document.rs` | `xlsx_abime_ne_panique_jamais` |
| `core/src/store/catalog.rs` | `Compact` (colonnes), `Builder`, `top` ; `CatalogImage` partage la base |
| `core/src/query/names.rs` | `Catalog` = base compacte + superposition (section 5) |
| `app/src/engine.rs` | après l'écriture de `noms.ixn`, la base est remplacée (« rebasage ») |
| `ui/src/explorer/gridPlan.ts` | place des tuiles d'une grille groupée, pur et testé (section 6) |
| `ui/src/explorer/Grid.vue` | vue « Par date » en vignettes |
| `ui/src/explorer/groups.ts`, `folderPrefs.ts` | `DateBasis` : arrivée ou modification (section 7) |
| `core/src/duplicates.rs` | fichiers au contenu identique (section 8) |
| `app/src/main.rs`, `ui/src/explorer/Home.vue` | `downloads_duplicates`, carte Téléchargements |
| `bench` | `names --scope`, `duplicates <dossier>` |
| `ui/tests/basis_grid.test.ts` | `npm test` |
| `app/src/explorer.rs` | un test sur le chemin long du dossier temporaire (section 2) |

Rien n'a changé dans les formats sur le disque : ni `segment.rs`, ni `manifest.rs`, ni
`noms.ixn` (même `VERSION`, mêmes octets ; Norl-Launc n'a rien à faire).

## 2. Intégration continue (GitHub Actions)

Le dépôt est privé (`olprezv/IndexFiles`) ; les minutes de GitHub y sont comptées,
celles de Windows deux fois plus. D'où trois tâches :

| Tâche | Quand | Quoi |
|---|---|---|
| `coeur-linux` | chaque envoi | `fmt --check`, `clippy -D warnings` (cœur, CLI, banc), `test` du cœur et du CLI |
| `interface` | chaque envoi | Node 24 : `npm ci`, `npm run build` (`vue-tsc` + Vite), `npm test` |
| `tout-windows` | à la main (`workflow_dispatch`) ou le lundi à 5 h | l'interface, puis `clippy --workspace` et `cargo test --workspace` (application comprise) |

- La chaîne Rust est fixée (`RUST_TOOLCHAIN: 1.99.1`) : une nouvelle version de clippy
  ne doit pas faire échouer un envoi sans rapport.
- `--no-fail-fast` : tous les échecs d'un coup, pas seulement le premier.
- L'application (Tauri, WebView2) ne compile que sous Windows, d'où la tâche à part.
- **Linux** n'est pas une cible : il sert à vérifier vite et pour pas cher le cœur, qui
  ne dépend pas de Windows. Les tests qui en dépendent (chemins `C:\`, Corbeille,
  progression de `CopyFileExW`, regroupement des événements du watcher) portent
  `#[cfg(windows)]` avec la raison en commentaire. Deux avertissements propres à Linux
  ont été corrigés (`mut` inutile hors Windows, `png_size` utilisé seulement sous
  Windows).
- Premier passage Windows : un seul échec, `lister_chercher_dans_le_dossier`. Le
  dossier temporaire du runner est un **nom court 8.3** (`C:\Users\RUNNER~1\…`).
  L'explorateur retrouve la casse d'un chemin tapé en minuscules en relisant chaque
  dossier parent ; or aucune liste ne contient `RUNNER~1` (elle donne le nom long).
  Personne ne tape un nom 8.3 dans la barre d'adresse : le test part maintenant du
  chemin long (`canonicalize`, sans le préfixe `\\?\`).

Aucun secret, aucune publication : la CI ne fait que compiler et tester.

## 3. Allers-retours tirés au hasard (`store/roundtrip.rs`)

L'index compresse ses listes (delta + varint, jalon 2). Une erreur d'un bit dans le
codage ne se voit pas sur les fixtures si aucune n'a la valeur qui la déclenche. D'où
des essais **tirés au hasard**, avec un générateur maison :

- **splitmix64** : 64 bits d'état, une addition et deux multiplications par tirage.
  Graine fixe (les échecs se reproduisent), changeable par `INDEXFILES_GRAINE=<n>`.
  `graine_reproductible` vérifie la première valeur de la graine 0
  (`0xE220_A839_7B1D_CDAF`, la valeur de référence de l'algorithme).
- `Rng::wide` tire des nombres de toutes les tailles (de 1 à 64 bits utiles), pour
  couvrir chaque longueur de varint, pas seulement les petits.

| Test | Ce qu'il vérifie |
|---|---|
| `varints_aller_retour` | bornes (0, 127, 128, `u32::MAX`, `u64::MAX`…) et 200 000 valeurs |
| `sauter_des_varints_egale_les_lire` | sauter (jalon 9) arrive au même endroit que lire |
| `varints_sur_octets_quelconques` | des octets au hasard : une erreur, jamais une panique |
| `segments_aller_retour` | 60 segments au hasard : documents, fréquences, positions, ordinaux relus à l'identique |
| `table_de_chaines_aller_retour` | le vocabulaire (`strtable`) |
| `segment_abime_refuse_sans_panique` | un segment aux octets changés : refusé (CRC) ou lu, sans panique |

Un terme sans aucune occurrence n'est pas écrit (c'est voulu) : le test le saute.

## 4. Documents abîmés (`tests/corrupt_files.rs`)

Un PDF à moitié téléchargé ou une clé arrachée finissent toujours par arriver. La règle
du projet : un fichier illisible est noté puis ignoré, **jamais** une panique. Le test
prend les vraies fixtures et les abîme de six façons : bits changés, fichier tronqué,
morceau remis à zéro, octets quelconques, morceau recopié ailleurs, chiffres changés en
`9` (longueurs et décalages d'un PDF). Chaque copie passe par `extract_file` (l'index) et
`document::read` (l'aperçu), sous `catch_unwind`.

| Fixture | Tours |
|---|---|
| `signal.pdf` (texte) | 150 |
| `scan_rolle.pdf` (scanné) | 120 |
| `scan_ccitt.pdf` (CCITT, rendu par Windows) | 80 |
| `cours_integrales.docx` | 600 |
| `td_series.pptx` | 120 |

Environ 9 s en tout. Les copies sont écrites dans `CARGO_TARGET_TMPDIR`, rien n'est
ajouté aux fixtures. Le XLSX de l'aperçu a son propre test (troncature, bit changé et
zéros **à chaque position**, en ZIP stocké et compressé). Aucune panique trouvée.

## 5. Le catalogue des noms, compact en mémoire

Le jalon 17 gardait en mémoire un `Item` par fichier ou dossier (chemin, nom, clé
repliée, taille, date) ; le jalon 21 a écrit sur le disque une forme compacte
(`noms.ixn`), lue par Norl-Launc. L'application gardait la forme large : **+65,6 Mo**
pour les 229 429 entrées de `D:\`.

### La forme compacte (`Compact`)

Une table en colonnes, une ligne par entrée, **dans l'ordre des chemins** (le contenu
d'un dossier est donc contigu) :

| Colonne | Contenu |
|---|---|
| `parents` | indice du dossier parent ; bit 31 : c'est un dossier ; bit 30 : une racine |
| `name_ends` | fin du nom dans `names` |
| `names` | tous les noms, bout à bout |
| `sizes`, `mtimes` | taille et date |
| clés | la forme repliée (`fold_name`) seulement pour les noms non ASCII ; le nom natif seulement pour les noms qui ne sont pas de l'Unicode valide |

Un chemin se reconstruit en remontant les parents. Le `Builder` reçoit les entrées
dans l'ordre d'un parcours trié (`walkdir` trié par nom ; un parcours en préordre trié
donne l'ordre des `Path`). `subtree(dir)` est donc une **plage** (deux recherches
dichotomiques) : une recherche limitée à un dossier ne regarde que sa plage.

### Base + superposition (`Catalog`)

Le watcher change le catalogue en continu, et une table en colonnes ne s'insère pas. Le
`Catalog` est donc :

- `base: Arc<Compact>` : immuable, partagée (l'image écrite sur le disque la partage
  aussi, sans copie) ;
- `hidden` : un ensemble de bits, les lignes de la base effacées ou remplacées ;
- `added` : les entrées nouvelles (forme large), triées par chemin ;
- `log` : les changements (`Patch`) appliqués depuis la base ;
- `base_id` : un numéro par base, contre le problème « ABA » (une image prise sur une
  base, rendue après qu'une autre l'a remplacée, est refusée).

Une recherche fusionne les résultats de la base (lignes non cachées) et ceux de
`added`, à égalité départagés par le chemin : exactement l'ordre de l'ancienne
recherche. Quand la superposition grossit (`max(base/16, 4096)` entrées), la base est
reconstruite (`rebase_now`).

### Le rebasage après écriture

L'application écrit `noms.ixn` regroupé (jalon 21). L'image est prise sous le verrou de
lecture (250 ms sur `D:\`), écrite sans verrou, puis **devient la base** :
`rebase(image)` rejoue les changements arrivés pendant l'écriture (`log` depuis
`origin`) et remplace la base sous le verrou d'écriture (468 µs). La base en mémoire et
le fichier partagent alors les mêmes colonnes.

### Tests

`overlay_tests` compare, après des centaines de changements au hasard (ajouts,
suppressions, sous-arbres entiers, images prises et rendues dans le désordre), chaque
recherche à une **référence naïve** (l'ancienne recherche sur une liste complète). Des
erreurs introduites exprès (départage à égalité, rejeu oublié) font échouer ces tests.

### Mesures (`D:\`, 229 429 entrées, application installée ouverte)

```
target/release/indexfiles-bench names 'D:\' --index-dir target/bench/noms-apres --runs 5 --scope 'D:\Cours'
```

| | Avant (jalon 22) | Après |
|---|---|---|
| Mémoire du catalogue | +65,6 Mo | **+11,2 Mo** (46,8 o par entrée) |
| Recherches courantes | | 5,6 à 9,6 ms |
| Recherche « a » (presque tout correspond) | 429 ms | 9,1 ms (`top` : `select_nth_unstable`, puis tri des seuls gardés) |
| Recherche limitée à `D:\Cours` | parcours complet | 24 à 103 µs |
| Image pour l'écriture (verrou de lecture) | | 250 ms |
| Remplacement de la base (verrou d'écriture) | | 468 µs |

## 6. Vue « Par date » en vignettes (`gridPlan.ts`, `Grid.vue`)

La maquette C du jalon 22 (cartes) n'a pas été gardée ; la grille groupée est faite
avec les pièces existantes : les en-têtes et le trait « dernière visite » de la liste,
les tuiles « petites » de la grille.

- Un troisième bouton dans « Rangement par date » : liste, journal, **vignettes**
  (`FolderView` `"dategrid"`, retenu par dossier comme les autres).
- `planGrid(layout, dims)` parcourt les rangées de la mise en page (`groups.ts`) : un
  en-tête ou le trait ferme la rangée de tuiles en cours et prend toute la largeur ;
  chaque groupe commence sur une rangée neuve. Résultat : la place de chaque tuile, les
  bandes, et pour chaque rangée de tuiles sa première et sa dernière.
- **Flèches haut et bas** : la dernière rangée d'un groupe peut être incomplète, donc
  « ± nombre de colonnes » ne marche plus. `vertical(plan, i, ±n)` va à la rangée
  voulue, à la même colonne si elle existe, sinon à sa dernière tuile. L'explorateur
  demande à la grille (`pane.vertical`) au lieu de calculer lui-même.
- La grille reste virtuelle : les tuiles sont triées par `y`, une recherche
  dichotomique (`firstBelow`) trouve la première visible.
- Sur les tuiles : point « nouveau », pastille « +N » des copies (un clic les déplie),
  copies dépliées en retrait, barre de progression d'un téléchargement en cours, date
  relative (« il y a 2 h »).

Rendus hors écran : `j23-grille*.png` dans `target/apercu-ui/`
(`dlview=dategrid`, `dlclosed=…`, `dlbasis=modified`).

## 7. « Par date » selon la modification (`DateBasis`)

Le rangement par date était fait pour Téléchargements (date d'**arrivée**, jalon 22).
Dans un dossier de cours, c'est la **modification** qui compte (le fichier copié d'une
clé hier, mais rédigé en 2024, appartient à 2024).

- `DateBasis = "arrival" | "modified"`, `dateOf(e, basis)`. La mise en page
  (périodes, « nouveaux », trait, frise) suit la date choisie ; `keysOf` aussi, pour
  déplier le bon groupe quand on révèle un fichier.
- Par défaut : arrivée pour Téléchargements, modification ailleurs. Un menu
  « Arrivée / Modification » apparaît en vue par date ; le choix est retenu par
  dossier (`FolderPrefs.basis`).
- La colonne et l'infobulle disent « Arrivé » ou « Modifié » selon le cas.
- La carte de l'accueil reste sur l'arrivée.

## 8. Fichiers au contenu identique (`duplicates.rs`)

Le jalon 22 repérait les copies d'un même **nom** (« x (1).pdf ») sans les lire : elles
pouvaient différer, d'où « Voir » seulement. Maintenant, deux fichiers sont dits
identiques **après comparaison octet par octet**, et la carte propose « Mettre à la
Corbeille… » pour les copies en trop.

### Lire le moins possible

1. Même **taille** (la liste du dossier la donne, rien n'est lu).
2. Même **empreinte des 64 premiers Ko** (CRC-32 du projet) : écarte presque tous les
   faux candidats.
3. Comparaison **octet par octet** par blocs de 64 Ko, arrêtée à la première
   différence. Une empreinte, même complète, ne prouve pas l'égalité : elle ne sert
   qu'à écarter.

Plusieurs classes de même taille sont possibles (deux paires différentes de 4 octets) :
chaque fichier est comparé au premier de chaque classe déjà formée.

### Mémoire et budget (`Finder`)

L'accueil relit le dossier toutes les 30 s. Le `Finder`, gardé dans l'état de
l'application, retient les empreintes et les verdicts par **(chemin, taille, date de
modification)** : un fichier inchangé n'est jamais relu ; un fichier modifié change de
clé, donc il est relu. Ce qui ne correspond plus à aucun fichier est oublié (la mémoire
suit la taille du dossier).

Chaque appel lit au plus **256 Mo** ; au-delà, le résultat est marqué `partial`, et la
carte redemande au tour suivant (les verdicts acquis restent). Un fichier de plus de
**1 Go** n'est jamais lu (deux images disque ne valent pas 8 Go de lecture pour une
carte d'accueil).

### Ce qui n'est jamais lu (`candidates_in`)

- les dossiers, les liens, les fichiers vides ;
- les téléchargements en cours (`.crdownload`, `.part`, `.partial`, `.download`,
  `.opdownload`, `.tmp`) ;
- un fichier modifié dans les 10 dernières secondes (peut-être encore en écriture) ;
- un fichier « dans le nuage » (OneDrive…) : le lire le téléchargerait
  (`icons::cloud_only`, jalon 16).

La lecture se fait dans un thread à part, en **priorité basse** (CPU et disque,
`watch::background_thread`).

### Lequel garder

Le nom d'origine plutôt qu'une copie numérotée par le navigateur (`x (1).pdf`, de 1 à 3
chiffres : « Chapitre (2024).pdf » n'en est pas une), puis le premier arrivé, puis le
nom le plus court. La Corbeille passe par la confirmation habituelle (Suppr) ; un
exemplaire de chaque groupe reste toujours. La pastille « Même nom » ne montre plus que
les copies « (1) » qui ne sont pas des doublons sûrs.

### Mesures

```
target/release/indexfiles-bench duplicates <dossier>
```

| Dossier | Candidats | 1er passage | Suivants |
|---|---|---|---|
| Documents (réel) | 44 | 38 ms, 1 doublon | 22 µs |
| Synthétique, 1,4 Go (600 fichiers, 60 copies, 60 quasi-copies au dernier octet changé) | 720 | 3 passages de 256 Mo au plus (123 ms, 51 ms, 5 ms, fichiers dans le cache) : 60 groupes exacts | |

Les quasi-copies (même taille, même début, dernier octet différent) sont bien écartées.

## 9. Tests

- `cargo test --workspace` : 277 tests de la bibliothèque passent, 6 ignorés (dont 6 pour les doublons,
  3 pour la superposition du catalogue, 7 allers-retours), plus les tests d'intégration
  (dont `corrupt_files`).
- `npm test` (dans `ui/`) : 19 tests, dont 7 nouveaux (`basis_grid.test.ts` : date
  choisie, nouveaux et trait, `keysOf`, place des tuiles, flèches sur rangées inégales,
  groupe replié, recherche dichotomique).
- CI : les trois tâches vertes (Windows après la correction de la section 2).

## 10. Pas vérifié dans la vraie application

Comme d'habitude, l'écran de l'auteur n'est pas touché : la grille groupée et la carte
ont été vues en rendus hors écran (données inventées). À regarder après la
réinstallation :

- Téléchargements en « Par date » vignettes : flèches, repli d'un groupe, « +N » ;
- un dossier de cours en « Par date » : la date de modification par défaut, le menu ;
- la carte de l'accueil, s'il y a des doublons dans Téléchargements ;
- la mémoire de l'application après une journée (le catalogue doit rester vers
  +11 Mo pour `D:\`).

## 11. Pistes

- Les doublons ailleurs que dans Téléchargements (un dossier de cours, un lecteur
  entier : il faudrait alors les tailles du catalogue des noms, et un budget beaucoup
  plus prudent).
- L'amélioration de la recherche reste la première chose à faire (`docs/A_FAIRE.md`) :
  il manque 3 ou 4 recherches réelles qui ne trouvent pas ce qu'elles devraient.
