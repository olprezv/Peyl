# Jalon 22 : Téléchargements rangés par date, carte de l'accueil, `--explorer --home`

Demandé le 2026-12-02. Le dossier Téléchargements doit se lire comme dans
l'Explorateur de Windows : dans l'ordre chronologique, par périodes, les dossiers en
bas. Quatre maquettes ont été montrées (A : liste par période, B : journal en frise,
C : cartes, D : idées en plus). Choix de l'auteur : **A et B, au choix**, et les idées
de D **sur l'accueil**, sauf « Ranger dans… », écarté.

Le même jour : `indexfiles-app.exe --explorer --home` (section 7).

## 1. Ce qui a changé

| Où | Quoi |
|---|---|
| `core/src/browse.rs` | `Entry.created_ns` : la date de création sur ce disque |
| `app/src/explorer.rs` | `EntryView.created` (ms) |
| `app/src/home.rs` | `HomeView.downloads` (dossier connu de Windows), `HomeConfig.downloads` (carte montrée) |
| `app/src/main.rs` | `explorer_peek` (lire sans surveiller), `--home`, `ExploreTarget` |
| `ui/src/explorer/groups.ts` | le regroupement, pur et testé |
| `ui/src/explorer/folderPrefs.ts` | vue retenue par dossier, dernière visite |
| `ui/src/explorer/FileList.vue` | en-têtes, frise, copies, trait « dernière visite » |
| `ui/src/explorer/ExplorerApp.vue` | sélecteur « Par date » / « Journal », vue par dossier |
| `ui/src/explorer/Home.vue` | carte « Téléchargements » |
| `ui/tests/groups.test.ts` | `npm test` |

## 2. La date d'arrivée

Windows regroupe Téléchargements par « Modifié le ». Ce n'est pas toujours le moment
où le fichier est arrivé : un zip extrait garde les dates de l'archive, une copie
depuis une clé garde celles d'origine. La **date de création sur ce disque**, elle,
est posée à l'arrivée (téléchargement, copie, extraction). Un déplacement sur le même
volume la garde, ce qui est juste aussi.

`arrival(e)` = `created`, sinon `modified` si la création est inconnue (0). Lire
`meta.created()` ne coûte rien de plus : `read_dir` reçoit déjà la date de création
de `FindNextFileW`. La colonne s'appelle donc « Arrivé », et l'infobulle d'une ligne
donne les deux dates.

## 3. Le regroupement (`groups.ts`)

Module pur : il reçoit les entrées du dossier, l'heure et l'état (groupes repliés,
copies dépliées, dernière visite), et rend une **mise en page** :

```ts
interface Layout {
  entries: EntryView[]; // les éléments montrés, dans l'ordre de l'écran
  rows: Row[];          // head | entry | more | mark | pad
}
```

`entries` remplace `listing.entries` partout dans l'explorateur : sélection, curseur,
Maj+clic, clavier, Ctrl+A ne voient que ce qui est à l'écran. Un groupe replié
n'est donc jamais sélectionné « dans le dos » de l'utilisateur (Suppr ne touche que
ce qu'il voit). Chaque ligne `entry` porte `index`, sa place dans `entries`.

**Ordre** : téléchargements en cours (`.crdownload`, `.part`, `.partial`,
`.download`, `.opdownload`) en tête, puis les fichiers du plus récent au plus ancien,
puis les dossiers (eux aussi du plus récent au plus ancien). Le tri par colonne ne
s'applique pas : les en-têtes de colonnes sont inactifs dans ces vues.

**Périodes** (vue « Par date ») : Aujourd'hui, Hier, Plus tôt cette semaine (la
semaine commence le lundi), Semaine dernière, Plus tôt ce mois-ci, Le mois dernier,
Plus tôt cette année, puis une par année. Les bornes sont calculées au calendrier
(minuit local, `new Date(a, m, j)`), justes même un jour de changement d'heure. La
première période qui contient la date l'emporte : un lundi, dimanche est « Hier »
et non « Semaine dernière ». Une date dans le futur compte pour aujourd'hui. Les
groupes vides n'apparaissent pas. Chaque en-tête donne le nombre de fichiers et leur
taille (copies comprises) ; un clic le replie.

**Repères** (vue « Journal ») : un par jour pour les 14 derniers jours (grand
chiffre, « mer. · aujourd'hui »), puis un par semaine pendant 8 semaines (« Sem. 46 »,
« 9 – 15 nov. », numéro ISO 8601), puis un par mois. Les repères de semaine et de mois
au-delà de 5 fichiers n'en montrent que 4, puis « + N autres · taille — tout voir ».
Un repère d'un seul fichier reçoit une ligne vide (`pad`) : son petit texte tient
sur deux lignes.

**Copies** : « Rapport (2).pdf » et « Rapport.pdf » ont la même clé
(`versionKey` : le ` (n)` retiré, en minuscules ; « Chapitre (2024).pdf » n'est pas
une copie, au plus 3 chiffres). La plus récente représente la famille, avec
« + N versions » ; un clic déplie les autres juste en dessous, en retrait, quelle que
soit leur date.

**Dernière visite** : un trait jaune sépare les fichiers arrivés depuis la dernière
visite des autres, et ces fichiers ont un point jaune. Le trait tombe avant
l'en-tête si la limite est au début d'un groupe. Pas de trait si tout est nouveau,
si rien ne l'est, ou si la visite est inconnue (première fois).

**Hauteur fixe** : toutes les lignes (en-têtes, trait, « tout voir ») ont la hauteur
d'une ligne de fichier (28 px). La liste reste virtuelle : la position d'une ligne
est `rang × 28`, et `rowOf` (un `Int32Array`) donne la ligne d'un élément, pour le
garder visible au clavier. Le repère de la frise déborde sur la ligne suivante
(positionné hors du flux de la grille).

## 4. Vue retenue par dossier (`folderPrefs.ts`)

Avant, la vue (grandes vignettes, liste…) était **une** pour tous les dossiers. Il
faut maintenant que Téléchargements reste « Par date » sans imposer ça aux cours.

- `localStorage["indexfiles.explorer.folders"]` : `{ [dossier]: { view, collapsed, at } }`.
- Choisir « Par date » ou « Journal » l'enregistre pour ce dossier. Choisir une autre
  vue dans un dossier qui a déjà la sienne (ou dans Téléchargements) l'enregistre
  pour ce dossier aussi. Partout ailleurs, la vue commune change, comme avant.
- Téléchargements sans choix enregistré : « Par date ».
- Une mesure (`INDEXFILES_PERF=vue=…`) ignore ces choix.
- Au plus 300 dossiers ; les plus anciens sont oubliés. Clé : chemin en minuscules
  sans barre finale.

`localStorage["indexfiles.explorer.visits"]` : la dernière visite de chaque dossier
rangé par date, et toujours de Téléchargements, quelle que soit sa vue (les
« nouveaux » de la carte de l'accueil en dépendent). En entrant, la valeur lue devient la « visite précédente » de
l'affichage ; puis l'heure est enregistrée, et à nouveau à chaque relecture du
dossier. Le trait reste donc stable pendant qu'on regarde le dossier, et les fichiers
arrivés pendant ce temps reçoivent leur point.

Comme tout le `localStorage`, ces choix sont ceux de l'application installée même en
essai (`INDEXFILES_DATA_DIR` n'isole pas WebView2).

Ouvrir un fichier caché par un repli (« Montrer dans le dossier », renommage, carte de
l'accueil) déplie ce qu'il faut (`keysOf` donne le groupe, la famille et le repère).

## 5. La carte « Téléchargements » de l'accueil

Entre « Ce PC » et les cours, si Windows a un dossier Téléchargements
(`FOLDERID_Downloads`, là où il a été déplacé) :

- les téléchargements en cours (taille qui monte, point qui pulse ; relu toutes les
  3 s tant qu'il y en a, sinon toutes les 30 s) ;
- les 5 derniers arrivés, copies repliées, point jaune pour les nouveaux, et
  « N nouveaux depuis ta dernière visite » ;
- **Nettoyage** : les installeurs (`.exe`, `.msi`, `.msix`, `.appx`…) arrivés depuis
  plus de 7 jours ;
- **Doublons** : les copies « (1) », « (2) » d'un nom téléchargé plus récemment.

« Voir » ouvre Téléchargements avec ces fichiers sélectionnés (dépliés s'il le
faut). « Mettre à la Corbeille… » fait la même chose puis ouvre la confirmation
habituelle de Suppr : aucun nouveau chemin de suppression, jamais de suppression
définitive. « Doublons » ne compare pas les contenus : ce sont des copies d'un même
nom, pas forcément identiques, d'où « Voir » seulement.

La carte lit le dossier par `explorer_peek`, qui n'appelle pas `FolderWatch` :
`explorer_list` aurait remplacé le dossier surveillé par Téléchargements, et une
réponse arrivée après un changement de dossier aurait laissé le mauvais surveillé.

« Modifier l'accueil » propose « Masquer cette carte » (`HomeConfig.downloads`, vrai
par défaut, aussi pour un `home.json` écrit avant ce jalon).

## 6. Tests

- `npm test` (dans `ui/`) : `node --test` lit le TypeScript directement (Node 22.6+ ;
  ici Node 25). Aucune dépendance ajoutée. Les dates sont construites en heure locale :
  les tests valent dans tout fuseau. Périodes, bornes de semaine, copies, semaines ISO,
  libellés, ordre et index, repli, copies dépliées, trait, frise, carte de l'accueil.
- `cargo test` : `created_ns` lu ; `home.json` ancien → carte montrée.
- Rendus hors écran (`tools/apercu-ui/rendre.sh`, faux pont) :
  `"win=explorer&dl=1&scene=none"` (par date), `…&dlview=journal`,
  `…&dlview=date&dlclosed=lastWeek,partial` (groupes repliés), `"win=explorer&start=home"`
  (carte). Le faux pont pose une visite « hier 18:20 ».

## 7. `--explorer --home`

`indexfiles-app.exe --explorer --home` ouvre l'explorateur sur l'accueil : l'onglet
Accueil s'il existe (activé), sinon un nouvel onglet Accueil ; les autres restent.

- Déjà lancé : l'instance unique émet `explore-home` (sans charge). `explore` garde
  sa charge d'avant (un chemin) : rien ne change pour ses autres appelants.
- Fermé : `explorer_target` renvoie `{ kind: "home" }` ou `{ kind: "path", path }`
  (`ExploreTarget`, sérialisé avec `serde(tag, content)`).
- `--home` l'emporte sur un chemin donné en même temps ; seul, sans `--explorer`, il
  ne fait rien. Activé alors qu'il l'est déjà, l'onglet revient à l'accueil lui-même
  (Corbeille ou recherche fermées).

## 8. Pas vérifié dans la vraie application

L'application installée tournait pendant tout le travail (instance unique : une
version de debug lui aurait passé ses arguments). Vérifié : tests, `clippy`,
construction, rendus hors écran. À faire après réinstallation : ouvrir
Téléchargements, essayer les deux vues, un téléchargement en cours, la carte, et
`--explorer --home` application ouverte puis fermée.

## 9. Téléchargements en cours (après le jalon 22)

Norl écrit sous le **nom final** dès le début (pas de `.crdownload`) : rien sur
le disque ne disait qu'un fichier était inachevé, ni ce qu'il en restait. Norl
écrit désormais `downloads-progress.json` (contrat :
`D:\Code\Norl\docs\downloads-progress.md`, Norl PR #115).

- **Lecture** (`crates/app/src/norl_progress.rs`, commande `downloads_progress`) :
  `%APPDATA%\Norl\` puis `%APPDATA%\Norl-dev\`, réunis (un chemin une fois).
  Ignoré si `version` ≠ 1 ou si `updated` a plus de 10 s (Norl fermé ou planté).
  Lecture refusée un instant (renommage atomique) : trois essais à 25 ms. Nombres
  négatifs ou infinis : « inconnu » (0). Lecture seule, aucun réseau.
- **Table** `pathKey(chemin en minuscules) → progression`, passée à `layout` et
  `downloadsSummary` : `inProgress` = extension de navigateur **ou** chemin dans
  la table. Ces fichiers rejoignent le groupe « En cours ».
- **Affichage** : dans la liste, « 1,2 Mo sur 3,8 Mo · encore 5 s » à la place
  de la date et du type, et une barre fine sous la ligne ; dans le journal, le
  texte en bout de nom. En pause ou interrompu : gris, sans temps restant.
  Taille totale inconnue : un trait qui glisse (immobile si l'animation est
  réduite par Windows). Sur l'accueil, la même barre et le même texte ; un
  fichier dangereux téléchargé à l’écart (`awaiting`) est montré à part, « à
  l’écart, à garder dans Norl », tant que Norl le liste (il l’en retire une fois
  fini).
- **Autres navigateurs** : en plus des extensions, un fichier de Téléchargements
  qui a grossi entre deux lectures est « en cours » pendant 8 s (taille reçue
  seulement, total inconnu). Seulement dans Téléchargements, pour ne pas marquer
  un journal ou un enregistrement qui grossit ailleurs.
- **Rythme** : l'explorateur lit le fichier chaque seconde quand quelque chose est
  en cours, toutes les 3 s sinon, toutes les 10 s fenêtre cachée ; quand un
  téléchargement disparaît de la table, le dossier est relu (taille finale).
  L’accueil lit la progression chaque seconde pendant un téléchargement, toutes
  les 5 s sinon ; il ne relit le dossier que pendant un téléchargement, quand la
  liste de Norl change, ou toutes les 30 s.
- **Tests** : 4 en Rust (contrat, périmé, version, champs insensés, fichier
  absent), 1 de plus dans `ui/tests/groups.test.ts` (texte, temps restant, part
  reçue, groupe « En cours », carte).
- **Pas vérifié** avec un vrai téléchargement dans Norl : à faire après
  réinstallation.

## 10. Pistes

- Grouper aussi la vue en vignettes (la maquette C).
- « Par date » sur la date de modification, au choix, pour d'autres dossiers.
- Doublons à contenu identique (comparer tailles puis empreintes) pour proposer la
  Corbeille directement.
