# Jalon 25 : ouverture sur l'accueil et favoris

Demandé le 2026-12-06. C'était ce que l'auteur appelait « reprendre en partie le
design » (noté le 2026-11-20 sans plus de détails) :

1. « Quand je ferme Peyl et le rouvre, je ne suis pas sur le menu principal mais là
   où j'avais fermé. »
2. « J'aimerais bien mettre des favoris accessibles à n'importe quel moment. »
   Environ quatre dossiers.

Pour les favoris, l'emplacement a été choisi sur maquettes
(https://claude.ai/artifact/A1x8GFezTGwxLsFWrYjtzw). Quatre places ont été dessinées
dans la fenêtre de l'explorateur :

| | Place | Retenue |
|---|---|---|
| A | en tête de la colonne de gauche, au-dessus de l'escalier | **oui** |
| B | une barre de pastilles sous la barre du haut, comme dans un navigateur | non |
| C | une étoile dans la barre du haut, qui ouvre un menu | non |
| D | un rail d'icônes tout à gauche, le nom au survol | non |

Seuls l'interface et un petit fichier de l'application changent. Le format de l'index,
le `MANIFEST`, les segments et `noms.ixn` sont inchangés : pas de réinstallation
forcée, rien à reconstruire.

## 1. Ouverture sur l'accueil

Avant (jalon 11) : à chaque ouverture, l'explorateur rouvrait les onglets de la
dernière fois (`localStorage`, clé `indexfiles.explorer.tabs`), sur l'onglet actif.
Fermer l'explorateur le ferme vraiment (seule la fenêtre de recherche se cache), donc
on retombait dans le dernier dossier ouvert.

Maintenant :
- l'explorateur s'ouvre sur **un seul onglet, l'Accueil** ;
- l'onglet demandé à l'ouverture (`--explorer <dossier>`, Ctrl+E dans la fenêtre de
  recherche, `--explorer --home`) s'ajoute à côté et devient actif, comme avant ;
- nouveau réglage **« Rouvrir les onglets de la dernière fois »** (fenêtre des
  réglages, désactivé par défaut) : coché, on retrouve le comportement d'avant.

Les onglets sont toujours enregistrés, même réglage décoché : en cochant la case, on
retrouve ceux de la dernière fenêtre fermée, pas ceux d'il y a des semaines.

Le réglage vit dans `settings.json` (`restoreTabs`, `Settings::restore_tabs`). Un
ancien fichier, sans le champ, donne `false` (`#[serde(default)]`). L'explorateur le
lit au démarrage, avec les aperçus (`readPreviews`), avant de choisir ses onglets.

## 2. Les favoris

### Ce qu'on voit

- Un bloc **« Favoris »** en tête de la colonne de gauche, au-dessus de l'escalier,
  séparé par un filet. Il est là dans tous les dossiers. L'accueil n'a pas de colonne
  de gauche : ses dossiers sont déjà sur la page.
- Chaque favori : un carré de couleur, le nom, et `Ctrl 1` à `Ctrl 9` pour les neuf
  premiers. Le dossier affiché est surligné.
- **Couleur** : celle du dossier de cours de l'accueil qui contient le favori (le plus
  proche, comme la couleur de l'escalier), sinon la couleur neutre.
- **Nom** : celui du dossier, sauf pour un dossier de l'accès direct, qui garde son nom
  de l'accueil (« Downloads » s'affiche « Téléchargements »).
- Sans favori, une ligne d'aide : « L'étoile à côté du titre ajoute le dossier
  affiché. »
- Un favori dont le dossier n'existe plus (clé USB débranchée, dossier déplacé) reste
  dans la liste, en gris barré, avec « Introuvable : … » au survol. La liste est
  relue quand la fenêtre revient au premier plan : le favori redevient normal dès que
  le dossier est de retour. Le retirer est un choix de l'utilisateur, jamais
  une décision de l'application.

### Ce qu'on fait

| Action | Comment |
|---|---|
| Ajouter ou retirer le dossier affiché | l'**étoile** à côté du titre (dorée et pleine s'il est en favori), ou clic droit dans le vide → « Ajouter ce dossier aux favoris » |
| Ajouter ou retirer un sous-dossier | clic droit sur le dossier → « Ajouter aux favoris » / « Retirer des favoris » |
| Retirer depuis la liste | la croix qui remplace `Ctrl n` au survol de la rangée |
| Aller à un favori | clic, ou **Ctrl+1 à Ctrl+9** de partout dans l'explorateur, même depuis la barre de recherche ; clic du milieu : dans un nouvel onglet |
| Ranger | glisser un favori dans la liste ; un trait montre où il ira |
| Déposer des fichiers dans un favori | glisser des fichiers dessus, comme sur une marche de l'escalier (mêmes règles : déplacer sur le même lecteur, copier vers un autre, Ctrl copie, Maj déplace) |

Un nouveau favori va à la fin de la liste. Retirer un favori ne touche jamais au
disque.

### Où ils sont enregistrés

Dans `<données>\favoris.json` (`%LOCALAPPDATA%\IndexFiles\favoris.json`) :

```json
{
  "paths": [
    "D:\\Cours\\S5 Thermodynamique",
    "D:\\Basics"
  ]
}
```

Pourquoi un fichier à lui :
- pas dans `home.json` : l'absence de ce fichier veut dire « accueil calculé »
  (jalon 14). Ajouter un favori l'aurait créé, et l'accueil aurait cessé de suivre
  les dossiers indexés ;
- pas dans `settings.json` : la fenêtre des réglages le réécrit en entier, et
  écraserait un favori ajouté entre-temps (même raison qu'au jalon 14 pour l'accueil) ;
- pas dans le `localStorage` de WebView2 comme les onglets : les favoris sont des
  données de l'utilisateur. Ils doivent survivre à une réinstallation et rester
  lisibles dans un éditeur de texte.

## 3. Les structures

### Côté application (`crates/app/src/favorites.rs`)

- `Favorites { paths: Vec<PathBuf> }` : la liste dans l'ordre choisi.
  - `load` : fichier absent, abîmé ou commençant par un BOM → liste vide (abîmé) ou
    lue (BOM accepté). Jamais d'erreur : sans favoris, l'explorateur marche.
  - `save` : écriture atomique (`favoris.json.tmp` puis renommage), comme
    `settings.json` et `home.json`.
  - `cleaned` : retire les chemins relatifs et les doublons. Deux chemins sont le
    même dossier s'ils ne diffèrent que par la casse ou la barre finale (`C:\` garde
    la sienne : `C:` seul est le dossier courant du lecteur). Au plus 30 favoris.
- `FavoriteView { path, name, exists }` : ce que reçoit l'interface. `name` est le
  dernier composant du chemin, ou le chemin entier pour une racine (`D:\`).
- Deux commandes Tauri, dans `main.rs` :
  - `favorites_get` : la liste ;
  - `favorites_save(paths)` : enregistre **la liste entière** (ajout, retrait,
    nouvel ordre) et la renvoie nettoyée.

Toujours la liste entière, pour qu'il n'y ait qu'une seule commande et un seul
chemin de nettoyage. C'est l'interface qui calcule la liste suivante. Pas d'état en
mémoire : le fichier est minuscule, et seul l'explorateur l'écrit.

### Côté interface

- `ui/src/explorer/favorites.ts`, sans Vue, testé par `npm test`
  (`ui/tests/favorites.test.ts`) :
  - `key(path)` : la même clé de comparaison que côté Rust ;
  - `has`, `toggle` (ajoute à la fin ou retire), `move(from, to)` (ranger),
    `byDigit` (Ctrl+1 à 9) ;
  - `colorOf(path, courses)` : la couleur du dossier de cours le plus proche qui
    contient le favori. `D:\Cours2` n'est pas dans `D:\Cours` : on compare jusqu'au
    séparateur.
- `Steps.vue` (la colonne de gauche) reçoit `favorites: FavoriteRow[]` (chemin, nom,
  existe, couleur, dossier affiché ?) et émet `go`, `openTab`, `drop` (fichiers
  déposés), `reorder(from, to)` et `unfavorite(path)`.
- Ranger par glisser-déposer : un type de glisser à part
  (`application/x-indexfiles-favori`), distinct de celui des fichiers
  (`application/x-indexfiles-paths`). Une même rangée accepte donc les deux : un
  favori qu'on range, ou des fichiers qu'on dépose dans le dossier. La moitié haute
  d'une rangée place le favori avant elle, la moitié basse après.
- `ExplorerApp.vue` tient `favList` (lue au démarrage avec l'accueil, et relue quand la
  fenêtre revient au premier plan), calcule les rangées (`favRows` : couleur, nom de l'accès direct, dossier affiché), l'étoile du
  titre (`isFavorite`), les entrées du menu clic droit et Ctrl+1 à 9. Ce raccourci
  passe **avant** le test « on tape dans un champ » : il marche aussi depuis la barre
  de recherche. Il ne marche pas quand l'aperçu en grand est ouvert, qui garde tout le
  clavier.

### Rendu hors écran

`tools/apercu-ui/mock.js` connaît les deux commandes. Paramètre `favs=0` : aucun
favori ; `favs=absent` : le quatrième est sur un lecteur `E:` absent. Le faux réglage
`restoreTabs` vaut vrai sauf avec `start=home`, pour que les scènes existantes
s'ouvrent toujours sur leur dossier.

```
tools/apercu-ui/rendre.sh favoris "win=explorer&favs=absent" 1280 800 1 dark
tools/apercu-ui/rendre.sh favoris-vide "win=explorer&favs=0" 1120 720 1 light
```

## 4. Tests

- Rust (`favorites.rs`) : fichier absent ou abîmé, aller-retour dans l'ordre, dossier
  absent gardé, doublons et chemins relatifs retirés, plafond de 30. Les chemins des
  tests sont pris sous `temp_dir()`, absolus sous Windows comme sous Linux (CI). Seul
  le test de la racine `D:\` est réservé à Windows (`#[cfg(windows)]` : `D:\` n'est
  pas un chemin absolu sous Linux).
- Rust (`settings.rs`) : un `settings.json` sans le champ donne `restoreTabs = false`.
- Interface (`favorites.test.ts`) : clés, ajout et retrait, rangement, Ctrl+chiffre,
  couleurs. `npm test` : 27 tests verts.
- `cargo fmt`, `cargo clippy --workspace --all-targets` sans avertissement,
  `cargo test --workspace` vert.

Rien n'a été vu dans la vraie fenêtre : seulement des rendus hors écran (Chrome
headless, données inventées).

### Remarque : dossier du projet renommé

Après le renommage du dossier (`D:\Code\IndexFiles` → `D:\Code\Peyl`), le
premier `cargo test --workspace` a échoué sur `core/tests/corpus.rs` (8 tests, 0 fichier
indexé). Cargo avait gardé un binaire de test compilé avec l'ancien
`env!("CARGO_MANIFEST_DIR")`, donc avec l'ancien chemin des fixtures. Les mêmes tests
passaient avec `-p indexfiles-core`, compilé à neuf. Remède :
`cargo clean -p indexfiles-core -p indexfiles-app -p indexfiles-cli -p indexfiles-bench`,
puis tout est vert. Rien à changer dans le code.

## 5. Comment l'essayer

Avec un dossier de données temporaire, pour ne pas toucher aux vrais favoris :

```powershell
$env:INDEXFILES_DATA_DIR = "$env:TEMP\peyl-essai"
cd ui; npm run build; cd ..
npm --prefix ui run tauri -- build --no-bundle
target\release\indexfiles-app.exe --explorer D:\Basics
```

Fermer d'abord le Peyl installé : son instance unique recevrait les arguments.

1. Dans un dossier, cliquer sur l'**étoile** à côté du titre : le dossier apparaît
   dans « Favoris », l'étoile devient dorée.
2. Clic droit sur un sous-dossier → « Ajouter aux favoris ». En ajouter 3 ou 4.
3. **Ctrl+1**, **Ctrl+2**… : on saute d'un favori à l'autre, même depuis la barre de
   recherche.
4. Glisser un favori plus haut ou plus bas dans la liste : l'ordre et les `Ctrl n`
   suivent.
5. Glisser un fichier sur un favori : il y est déplacé (ou copié vers un autre
   lecteur).
6. Survoler un favori → la croix le retire (le dossier reste sur le disque).
7. Fermer l'explorateur, le rouvrir : il s'ouvre sur **l'Accueil seul**. Les favoris
   sont toujours là. `favoris.json` est dans le dossier de données.
8. Réglages → cocher « Rouvrir les onglets de la dernière fois », ouvrir deux
   dossiers, fermer, rouvrir : on retrouve les deux onglets.

Pour l'application installée : `npm run bundle` puis installer
`target\release\bundle\nsis\Peyl_0.1.0_x64-setup.exe` (voir aussi `docs/jalon24.md`,
section 6, jamais vérifiée).

## 6. Ce qui n'est pas fait

- Pas d'étiquette ni de couleur choisies pour un favori : le nom et la couleur
  viennent du dossier et des cours de l'accueil. Facile à ajouter dans
  `Favorites` (`#[serde(default)]`) si le besoin se présente.
- Pas de favori qui soit un fichier : seulement des dossiers, comme demandé.
- Les favoris ne sont pas dans la fenêtre de recherche (Spotlight).
