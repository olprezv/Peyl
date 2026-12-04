# Jalon 24 : IndexFiles devient Peyl (nom et logo)

Demandé le 2026-12-03 : un nouveau nom et un vrai logo. Choisis sur planches
(https://claude.ai/artifact/62YbY4xdgzqBcHf4NWETkx), comme le hibou de Norl.

## 1. Le nom

- Premier tour, six vrais mots (Varde, Glane, Lode, Balise, Scrin, Kist) : refusés,
  « trop de vrais mots ».
- Deuxième tour, dix mots inventés, choisis pour le son : **Peyl** retenu.
- Disponibilité : aucun logiciel ni marque à ce nom trouvé par une recherche web
  (les plus proches : Pley, une appli pour salons de coiffure ; Peyleiy, Peylocei).
  Les registres officiels des marques n'ont pas été consultés.

## 2. Le logo

- Six monogrammes autour du P : refusés, l'auteur voulait « un vrai logo, comme avec
  Norl ».
- Série 1, neuf idées illustrées (luciole, perle, galet, feuillets, lanterne,
  alvéoles, boussole, taupe, cristal) : **Feuillets** retenu.
- Six variantes (Atelier, Nuit, Intercalaires, Éventail, Envol, Facettes) : **Nuit**
  retenu, « pour garder la vibe de Norl ». Une liasse de feuilles sombres en éventail
  sous un ciel étoilé ; la page trouvée sort du paquet, éclairée, avec une lueur ambre.

Deux sources, comme pour le hibou de Norl :

| Fichier | Tailles | Contenu |
|---|---|---|
| `crates/app/icons/source.svg` | 48 px et plus | étoiles, trois feuilles, lueur, lignes de texte |
| `crates/app/icons/source-petit.svg` | 32 px et moins | carré plein cadre, deux feuilles agrandies, ni étoiles ni lueur |

`icon.ico` réunit 16, 20, 24, 32 (petite source) et 48, 64, 256 (grande). Tauri
`icon` ne sait pas mélanger deux sources : `tools/icones/ico.mjs` assemble le `.ico`
(entrées PNG), et `tools/icones/LISEZMOI.md` donne les commandes pour tout refaire.

## 3. Ce qui change de nom, ce qui le garde

Changent (visible) :
- `productName` et `publisher` (`tauri.conf.json`) : « Peyl ». Donc le raccourci du
  menu Démarrer, le nom dans « Applications installées », la fenêtre de
  l'installeur, l'installeur lui-même (`Peyl_0.1.0_x64-setup.exe`) et le dossier
  d'installation proposé par défaut.
- Titres des fenêtres (recherche, explorateur), infobulle de la zone de
  notification, `<title>` de la page, textes des réglages et d'un message.

Gardent leur nom (interne), exprès :
- l'identifiant `fr.indexfiles` : profil WebView2 (`%LOCALAPPDATA%\fr.indexfiles`),
  donc vues, onglets et `localStorage` ;
- `%LOCALAPPDATA%\IndexFiles` : index, réglages, `emplacement-index.txt`, cache des
  vignettes ; Norl-Launc y trouve `noms.ixn` ; le CLI s'en sert aussi ;
- le programme `indexfiles-app.exe` et le CLI `indexfiles` ; les crates.

## 4. Passer d'IndexFiles à Peyl sans perdre l'installation

Le modèle NSIS de Tauri range tout sous le nom du produit : clé
`HKCU\…\Uninstall\<produit>`, raccourci `<produit>.lnk`, valeur `Run\<produit>` du
lancement au démarrage. Avec un autre nom, l'installeur de Peyl ne voit pas
l'ancien IndexFiles et s'installerait à côté.

Crochet `NSIS_HOOK_PREINSTALL` (`crates/app/installer-hooks.nsh`), avant la copie
des fichiers : si `Uninstall\IndexFiles` existe et que son `uninstall.exe` est là,
il le lance en silence (`/S _?=<dossier>`, on attend sa fin), puis retire
`uninstall.exe`, le dossier s'il est vide et la clé `Software\IndexFiles\IndexFiles`.
En silence, la case « Supprimer les données » reste décochée : le désinstalleur
retire le programme, le raccourci, la clé et la valeur `Run`, jamais les données.
Si Peyl s'installe dans le même dossier, `SetOutPath` le recrée.

Lancement au démarrage : la valeur `Run\IndexFiles` part avec l'ancien
désinstalleur. Au lancement, si le réglage est coché et que l'inscription manque,
Peyl se réinscrit sous son nom (`main.rs`, `setup`).

## 5. Norl

Norl trouvait l'application par `Uninstall\IndexFiles`. Changé dans Norl (branche
`peyl`, PR #116, commit `bf71897`) : clé `Peyl` d'abord, puis `IndexFiles`, et
textes visibles renommés. Fusionner la PR publie une version chez les amis : à faire
par l'auteur.

## 6. Essais

- `cargo fmt`, `cargo clippy --workspace --all-targets` sans avertissement,
  `cargo test --workspace` et `npm test` verts ; `npm run bundle` produit
  `target\release\bundle\nsis\Peyl_0.1.0_x64-setup.exe` (définitions vérifiées
  dans `target/release/nsis/x64/installer.nsi` : `PRODUCTNAME "Peyl"`,
  `MAINBINARYNAME "indexfiles-app"`, `BUNDLEID "fr.indexfiles"`).
- **Pas encore essayé en vrai** : l'installeur n'a pas été lancé, puisqu'il
  désinstalle l'IndexFiles installé de l'auteur. À vérifier au premier lancement :
  1. « Applications installées » montre Peyl et plus IndexFiles ;
  2. le menu Démarrer a « Peyl » et plus « IndexFiles » ;
  3. `%LOCALAPPDATA%\IndexFiles` est intact, l'index et les réglages reviennent,
     les vues de l'explorateur aussi ;
  4. Norl (après la PR #116) ouvre bien Peyl depuis les téléchargements et `!f`.
