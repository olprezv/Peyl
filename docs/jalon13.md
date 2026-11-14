# Jalon 13 : refonte de l'interface, l'explorateur d'abord

Demande de l'auteur (2026-11-14) : « refaire l'interface en utilisant le design », et « se
concentrer un peu plus sur l'explorateur que sur l'indexeur ».

J'ai compris « le design » comme la compétence de design d'interface de Claude Code
(*frontend-design*) : partir d'un parti pris visuel propre au sujet, plutôt que d'un gabarit
générique. Si tu pensais à autre chose (une maquette sur claude.ai, par exemple), dis-le.

Ce jalon ne touche **que l'interface** (`ui/src`). Aucun fichier Rust ne change, le format
sur disque non plus. La logique de l'explorateur (clavier, sélection, onglets,
glisser-déposer, gardes de séquence) est gardée telle quelle : sans tests d'interface, la
réécrire aurait été invérifiable.

## 1. Le parti pris

Le sujet est un explorateur de fichiers pour un étudiant ingénieur, sous Windows 11. Les
choix viennent de ce monde-là, pas d'un gabarit :

- **Deux matières.** En clair, le **cahier** : papier blanc, volet de gauche en papier
  calque (gris légèrement vert), encre du **stylo à bille bleu** pour la sélection et le
  focus. En sombre, l'**ardoise** : un vert-noir, du texte couleur craie, un bleu de craie
  pour l'accent. Le premier rendu hors écran est sorti en sombre, ce qui laisse penser que
  ton Windows est en thème sombre (à confirmer) : l'ardoise a donc été soignée autant que
  le cahier.
- **Une seule audace : le cartouche.** Le volet d'aperçu commence par une fiche dessinée
  comme le **bloc-titre d'un plan** (cadre extérieur appuyé, filets intérieurs fins, petites
  légendes et valeurs en DIN) : nom, type, taille, date, longueur, et l'état de la recherche
  s'il dit quelque chose d'utile. Tout le reste reste discret.
- **Le surligneur**, gardé du jalon 6, ne sert plus qu'à une chose : les passages trouvés
  (et la petite marque « contenu cherchable » du cartouche).

Ce que j'ai évité exprès : le fond crème avec accent terre cuite, le noir avec un accent
vert acide, les cartes arrondies identiques avec la même ombre, les étiquettes en
capitales espacées au-dessus de chaque titre.

## 2. Les jetons (`ui/src/style.css`)

Toutes les couleurs passent par des variables CSS, définies deux fois (clair et sombre).
Les couleurs en dur des composants (`#b4372f`, `#2f62b4`, `#fff`…) ont disparu.

| Jeton | Rôle | Clair | Sombre |
|---|---|---|---|
| `--surface` | liste, aperçu | `#ffffff` | `#1a201e` |
| `--rail` | volet de gauche, onglets, barre d'état | `#f0f2ef` | `#141917` |
| `--raise` | menus, boîtes de dialogue | `#ffffff` | `#222a27` |
| `--field` | champs, page d'aperçu | `#f6f7f5` | `#121715` |
| `--text` / `--text-2` | encre / mine de crayon | `#1a2226` / `#5b676d` | `#e6eae4` / `#9aa59f` |
| `--rule` / `--rule-strong` | filets | `#dde2de` / `#c6cdc8` | `#2b3431` / `#3a4541` |
| `--hover` / `--sel` | survol / sélection | `#ebeeea` / `#dde5fb` | `#232b28` / `#243058` |
| `--accent` | stylo bleu (sélection, focus, bouton principal) | `#2342c2` | `#93a9ff` |
| `--hl` | surligneur | `#ffe45c` | `#f5d64a` |
| `--danger` | erreur, Corbeille | `#b3261e` | `#f2877d` |
| `--f-pdf`, `--f-office`, `--f-code`, `--f-image` | pastilles d'extension | | |

Les **rayons** suivent la hiérarchie au lieu d'être partout les mêmes : 4 px pour une
ligne, 6 px pour un champ, 8 px pour un menu, 12 px pour une boîte de dialogue. Les
**ombres** n'existent que pour ce qui flotte (menu, dialogue).

Contrastes (texte sur fond) : `--text-2` atteint environ 5,8:1 en clair et 6,5:1 en sombre,
au-dessus du minimum de 4,5:1 pour du texte courant.

## 3. La typographie

Seulement des polices **livrées avec Windows 11** : la CSP interdit les polices web, et
l'application reste 100 % locale.

| Police | Rôle | Pourquoi |
|---|---|---|
| Segoe UI Variable | noms de fichiers, menus, texte courant | la police du système : un nom de fichier se lit comme dans Windows |
| **Bahnschrift** | dates, tailles, en-têtes de colonnes, barre d'état, cartouche | un DIN, la police des plans et de la signalétique, en chiffres tabulaires : les colonnes de nombres s'alignent |
| Sitka Text | début d'un document dans l'aperçu, extraits trouvés | une police à lire, dessinée pour l'écran |
| Cascadia Mono | extraits de code | |

Échelle : 11, 12, 13 (texte courant), 15, 18 (titre du cartouche) et 22 px (requête de la
fenêtre de recherche). Pas de capitales, sauf les étiquettes d'extension, qui sont des
abréviations (`PDF`).

## 4. Écran par écran

**Onglets.** Des intercalaires posés sur le calque : l'onglet actif prend la couleur de la
barre d'outils et s'y raccorde, avec l'icône de dossier de Windows. Un filet sépare deux
onglets inactifs. La croix n'apparaît qu'au survol (ou sur l'onglet actif).

**Barre d'outils.** Précédent, suivant, parent, actualiser ; puis l'adresse, la recherche,
« Nouveau dossier » (avec son nom écrit : c'est l'action la plus fréquente), et les réglages.
Les interrupteurs « fichiers cachés » et « volet d'aperçu » sont passés en bas à droite,
comme dans l'Explorateur de Windows.

**Fil d'Ariane.** Avant, un chemin long écrasait tous les dossiers (« Windows… › Us… ›
cam… »). Maintenant, le **dossier affiché reste toujours entier**, et ce sont les
premiers dossiers qui sortent par la gauche, avec un fondu. Technique : la rangée est
alignée à droite (`justify-content: flex-end`), mais un espace élastique placé après les
dossiers absorbe la place libre tant qu'il y en a. Quand le chemin tient, les dossiers
restent donc à gauche ; quand il déborde, l'espace tombe à zéro et le débordement part à
gauche.

**Liste.** Lignes de 28 px (`ROW` dans `FileList.vue`, à garder égal à `.row { height }`).
Les colonnes s'adaptent à la **largeur de la liste elle-même** (requêtes de conteneur
`@container`), pas à celle de la fenêtre : la liste sait si l'aperçu ou le volet de gauche
lui prennent de la place. Sous 640 px de liste, la colonne « Type » disparaît, et sous
420 px, la date aussi. L'en-tête suit (avant, l'en-tête gardait ses quatre colonnes et
« Taille » débordait sur l'aperçu). Dates et tailles sont en Bahnschrift à chiffres
tabulaires. L'en-tête et la liste réservent la même gouttière de barre de défilement
(`scrollbar-gutter: stable`) : les en-têtes restent au-dessus de leurs colonnes, qu'un
dossier soit long ou court. La marge de 4 px en haut de la liste est comptée par
`reveal()` (constante `PAD`) : au clavier, la ligne du curseur reste entière, même tout en
bas. La sélection est un fond bleu, et le curseur du clavier un cadre fin : on
distingue « sélectionné » de « là où est le clavier ». Les éléments coupés (Ctrl+X) sont
pâlis et en italique.

**Dossier vide.** Une phrase et ce qu'on peut faire : « Colle ou glisse des fichiers ici,
ou crée un dossier avec Ctrl Maj N. » Avant, le message était placé à 230 px du bord, en dur.

**Volet de gauche.** « Accès rapide » (les dossiers connus), puis « Ce PC » : chaque
lecteur montre une **jauge d'occupation** (rouge au-delà de 90 %) et « 38,2 Go libres sur
237,5 Go », puis l'arbre.

**Aperçu.** Le cartouche, puis le début du contenu posé comme une page. Sans sélection,
le nombre d'éléments en grand, en DIN. Quand la fenêtre fait moins de 800 px de large,
l'aperçu se cache pour laisser la place à la liste, son bouton disparaît de la barre
d'état, et plus rien n'est extrait pour lui (une seule condition, `paneShown`, lue avec
`matchMedia`). Ton choix Alt+P est gardé pour quand la fenêtre s'agrandit.

**Recherche dans l'explorateur.** Deux sections, « Par le nom » et « Dans le contenu »,
séparées par un filet. Les icônes de Windows remplacent les pastilles d'extension, qui
restent seulement en l'absence d'icône. Les extraits sont en Sitka, avec le surligneur.

**Menu contextuel, Corbeille, transferts.** Mêmes jetons. Les raccourcis du menu sont
écrits sobrement (« Ctrl Maj C ») au lieu d'une suite de touches dessinées. La boîte de la
Corbeille liste les éléments dans un encart défilant.

**Fenêtre de recherche (Alt+Maj+Espace) et réglages.** Une passe plus légère : les nouveaux
jetons, les boutons communs, la sélection en bleu.

## 5. L'index passe au second plan

| Avant | Après |
|---|---|
| Une pastille ambre sur chaque ligne indexée, un anneau sur chaque fichier en attente | Rien, sauf un **point rouge** sur un fichier illisible (le détail est au survol et dans le cartouche) |
| Un bandeau sur toute la largeur quand aucun dossier n'est indexé | Une mention en bas à droite, « Choisir un dossier à indexer », en bleu |
| « 4 821 documents indexés » en permanence dans la barre d'état | « Index à jour », « Indexation… 4 821 », « Index en erreur » ; les détails (nombre, dossier, message) sont au survol ; un clic ouvre les réglages |
| Pastille ambre devant le dossier indexé dans le volet de gauche | Une petite loupe grise à droite de son nom |
| Champ « Index » en ambre dans l'aperçu | Case « Recherche » du cartouche, seulement si elle dit quelque chose (en attente, illisible, format non lu, exclu) |
| « Rechercher dans l'index » | « Rechercher dans ce dossier », ou « dans les dossiers indexés » hors d'un dossier indexé |

Les échecs restent visibles : le point rouge sur la ligne, la case rouge du cartouche, et
« Index en erreur » en rouge dans la barre d'état.

## 6. Comment c'est vérifié sans voir ton écran

Je ne fais pas de captures de ton écran. Pour voir l'interface quand même, j'ai monté un
**banc de rendu hors écran**, versionné dans `tools/apercu-ui/` :

- `mock.js` remplace le pont de Tauri (`window.__TAURI_INTERNALS__` : `invoke`,
  `transformCallback`, `metadata`), avec des **données inventées** : un dossier
  « S5 Thermodynamique », des lecteurs, des résultats. Le faux pont ne touche jamais
  `ui/src` ni `ui/dist` : il n'est pas livré.
- `rendre.sh` copie `ui/dist`, ajoute la CSP de l'application (une violation se verrait
  donc aussi ici), et fait dessiner la page par **Chrome headless** dans un PNG
  (`target/apercu-ui/`). Aucune fenêtre ne s'ouvre, et Chrome utilise un profil à part.
- Des scènes rejouent les états, et chacune a été regardée : sélection multiple, menu
  contextuel, renommage, Corbeille, recherche, transferts (dont un échec), élément coupé,
  dossier vide, dossier sélectionné, fichier illisible, liste de 300 fichiers avec barre de
  défilement (touche Fin), et les phases de l'index (à jour, indexation, lecture seule,
  erreur, aucun dossier). Côté fenêtre de recherche : requête vide, résultats, aucun
  dossier indexé, réglages.
- Les rendus ont été faits en 640 × 400 (la taille minimale), 780 × 500, 900 × 560,
  1 000 × 640 et 1 120 × 720, aux échelles 100 % et 150 %, en clair et en sombre (pas
  chaque scène dans chaque combinaison).

Ces rendus ont fait corriger, avant le commit : l'en-tête de colonnes qui ne suivait pas
le masquage de « Type », le fil d'Ariane écrasé, un fondu qui effaçait aussi le cadre de
l'adresse, le chevron mal placé du lecteur, un raccourci coupé sur deux lignes, un
aperçu trop large dans une petite fenêtre. Deux autres défauts ont été repérés en relisant
le code (les premiers rendus cachaient les barres de défilement), puis corrigés et vérifiés
sur la liste de 300 fichiers : les en-têtes qu'une barre de défilement aurait décalés, et
la dernière ligne rognée de 4 px au clavier.

**Limites, à dire franchement :**

- Le rendu vient de Chrome, pas de la vraie fenêtre WebView2 de l'application (même moteur,
  mais rien n'a été vu dans l'application elle-même).
- Les icônes des rendus sont fausses (dessinées par `mock.js`) ; l'application affiche
  celles de Windows, en 32 px réduits à 18 px.
- Les polices ont été vérifiées à l'œil sur les rendus (Bahnschrift et Sitka sont bien
  présentes sur ce portable). Une police absente serait remplacée sans bruit.

Pour relancer un rendu (après `npm run build` dans `ui/`) :

```
tools/apercu-ui/rendre.sh liste "win=explorer&scene=list&tabs=1" 1120 720 1 dark
tools/apercu-ui/rendre.sh recherche "win=explorer&scene=search" 1120 720 1 light
```

## 7. Comment tester

1. Réinstaller : `target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`, reconstruit à
   la fin du jalon (`docs/jalon12.md`, section 5). Ou, sans installer :
   `npm run tauri -- build --no-bundle` puis `target\release\indexfiles-app.exe`.
2. À regarder en priorité :
   - un chemin profond : le dossier affiché doit rester entier dans l'adresse ;
   - rétrécir la fenêtre : la colonne « Type », puis la date, puis l'aperçu disparaissent ;
   - les deux thèmes de Windows (Paramètres → Personnalisation → Couleurs) ;
   - le cartouche sur un PDF, un dossier, un fichier illisible ;
   - la barre d'état : « Index à jour », puis le survol et le clic ;
   - la fenêtre de recherche (Alt+Maj+Espace) et les réglages.
3. Tests : `cargo test --workspace` (269 tests, inchangés) et `npm run build` (qui vérifie
   les types).

## 8. Ce qui n'a pas été fait (et la suite proposée)

La refonte est restée visuelle et structurelle. Pour **le jalon 14, l'explorateur
d'abord**, je propose, dans cet ordre :

1. **Dossiers épinglés** dans « Accès rapide » (glisser un dossier dessus, Désépingler).
2. **Sélection au lasso** à la souris (rectangle) : simple ici, puisque chaque ligne a une
   hauteur fixe.
3. **Filtre instantané par nom** dans le dossier affiché, même s'il n'est pas indexé (la
   recherche actuelle passe par l'index).
4. **Vue en icônes** (grille) à côté de la vue détaillée, puis des **miniatures** d'images
   et de PDF. Elle demande des icônes de Windows plus grandes (48 px et plus, changement
   dans `win32.rs`).
5. **Colonnes redimensionnables**, avec une largeur retenue.
6. **Presse-papiers de Windows** (`CF_HDROP`) : copier ici, coller dans l'Explorateur, et
   inversement.

Ces six pistes ne touchent pas à l'index. Celles de `docs/jalon11.md` (section 11) et de
`docs/jalon12.md` (section 8) restent valables.
