<p align="center">
  <img src="docs/readme/bandeau.jpg" alt="Peyl, l'explorateur qui lit tes fichiers" width="100%">
</p>

<h3 align="center">Un explorateur de fichiers qui retrouve n'importe quel passage de tes cours.</h3>
<p align="center">100 % local. Sans compte. Peyl n'ouvre aucune connexion<a href="#questions">*</a>. Moteur de recherche écrit de zéro, en Rust.</p>

<p align="center">
  <a href="#installer"><img src="docs/readme/installer.svg" alt="Installer Peyl sur Windows" height="56"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Windows-11-3fb98f" alt="Windows 11">
  <img src="https://img.shields.io/badge/moteur-Rust,_écrit_de_zéro-f0883e" alt="Moteur en Rust, écrit de zéro">
  <img src="https://img.shields.io/badge/télémétrie-aucune-a78bfa" alt="Aucune télémétrie">
  <a href="https://github.com/olprezv/Peyl/actions/workflows/ci.yml"><img src="https://github.com/olprezv/Peyl/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <br>
  <sub>interface en français · <a href="#in-english">English below</a></sub>
</p>

<br>

## Pourquoi Peyl

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🔎 Il lit tout</h3>
      Peyl cherche <b>dans</b> les fichiers : PDF page par page, Word, PowerPoint, Excel, notes, code, et même les <b>scans</b> avec l'OCR. Une faute de frappe ne l'arrête pas.
    </td>
    <td width="50%" valign="top">
      <h3>🗂️ Un vrai explorateur</h3>
      Vignettes, onglets, aperçu en grand avec <b>Espace</b>, copier-coller et glisser-déposer qui <b>n'écrasent jamais</b> rien, Corbeille de Windows. Il remplace l'Explorateur au quotidien.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🔒 Chez toi</h3>
      Tout reste sur ton disque. Pas de compte, pas de télémétrie, pas d'IA en ligne : aucune dépendance n'ouvre de connexion.
    </td>
    <td width="50%" valign="top">
      <h3>⚡ Rapide et léger</h3>
      Une recherche répond en moins d'une milliseconde sur 20 000 fichiers. L'indexation tourne en priorité basse, pensée pour un portable modeste.
    </td>
  </tr>
</table>

## En images

**La recherche (Alt+Maj+Espace)** : par le nom et dans le contenu, avec le passage trouvé et sa page. `carnott` est corrigé en `carnot`.

<img src="docs/readme/recherche.jpg" alt="La fenêtre de recherche de Peyl, résultats par le nom et dans le contenu" width="100%">

**L'accueil** : les disques, les téléchargements du jour (doublons et vieux installeurs signalés), une carte par matière.

<img src="docs/readme/accueil.jpg" alt="L'accueil de Peyl : disques, téléchargements et cours" width="100%">

**L'aperçu en grand (Espace)** : PDF, images, vidéos, sons, et documents Office affichés sans Office, diapositives en couleurs comprises.

<img src="docs/readme/apercu.jpg" alt="Une présentation PowerPoint ouverte dans l'aperçu de Peyl" width="100%">

**Les téléchargements rangés par date d'arrivée** : en cours, aujourd'hui, hier… avec un trait à la dernière visite.

<img src="docs/readme/par-date.jpg" alt="Le dossier Téléchargements rangé par date d'arrivée" width="100%">

**Clair ou sombre** : selon Windows, ou au choix.

<img src="docs/readme/clair-sombre.jpg" alt="L'explorateur de Peyl en clair et en sombre" width="100%">

<sub>Images rendues hors écran avec des fichiers inventés (`tools/readme/fabriquer.sh`).</sub>

## Installer

Il n'y a pas encore de version publiée : l'installeur se construit depuis ce dépôt.

1. Installer [Rust](https://rustup.rs) (stable, MSVC) et [Node.js](https://nodejs.org).
2. Dans `ui/` : `npm install`, puis `npm run bundle`. L'installeur arrive dans
   `target/release/bundle/nsis/Peyl_0.1.0_x64-setup.exe`.
3. Le lancer. Il s'installe pour l'utilisateur seul, **sans droits administrateur**, et
   crée un raccourci dans le menu Démarrer. Windows peut afficher « Windows a protégé votre
   ordinateur » (SmartScreen), parce que l'installeur n'est pas signé : cliquer sur
   **Informations complémentaires**, puis **Exécuter quand même**.
4. Au premier lancement, choisir les dossiers à indexer dans les réglages.

Pour l'OCR (facultatif), installer [Tesseract](https://github.com/UB-Mannheim/tesseract/wiki)
avec les langues `fra` et `eng`, puis l'activer dans les réglages.

## Tout ce qu'il sait faire

<details>
<summary><b>Recherche</b></summary>
<br>

- **Partout, au clavier** : Alt+Maj+Espace ouvre la fenêtre de recherche depuis n'importe quelle application (raccourci modifiable). Ctrl+F cherche dans le dossier affiché de l'explorateur.
- **Par le nom** dans tous les fichiers et dossiers indexés, et **dans le contenu**, avec le passage trouvé et les mots surlignés.
- **Classement BM25**, phrases exactes (`"série de Fourier"`), exclusions (`-brouillon`), `OR`.
- **Fautes de frappe** tolérées (`fourrier~`, et sans rien demander quand rien ne correspond exactement).
- **Français et anglais** : accents, pluriels et conjugaisons ramenés à la même racine, langue de chaque fichier détectée.
- **Filtres** : `type:pdf`, `-type:md`, `modifié:2025-09`, `modifié:7j`, `taille:>10mo`, `taille:2mo..20mo`, `dans:Maths`, `dans:"Web Prog"`, `-dans:Archives`.
- **À la bonne place** : un résultat s'ouvre à la bonne page d'un PDF ou à la bonne ligne d'un fichier de code.

</details>

<details>
<summary><b>Formats lus</b></summary>
<br>

- **Texte, Markdown, code** : UTF-8 avec ou sans BOM, UTF-16, Windows-1252, fins de ligne Windows.
- **PDF**, page par page.
- **Word** (DOCX, en-têtes compris), **PowerPoint** (PPTX), **Excel** (XLSX).
- **OCR** avec Tesseract (désactivé par défaut) : images, PDF scannés (même en CCITT ou JBIG2), images collées dans un DOCX ou un PPTX, pages à l'envers.
- Un fichier abîmé ou illisible est noté puis ignoré, sans jamais arrêter l'indexation.

</details>

<details>
<summary><b>Explorateur</b></summary>
<br>

- **Chemin en escalier** à gauche : chaque dossier parent est un intercalaire, ses voisins dessous.
- **Vues** : grandes vignettes, petites vignettes, détails, compacte. Vignettes de Windows pour tout, pages de PDF comprises.
- **Onglets** (Ctrl+T, Ctrl+W, Ctrl+Tab), retenus d'une session à l'autre, comme la taille de la fenêtre.
- **Copier, couper, coller, glisser-déposer** : jamais d'écrasement (« (2) » ajouté au nom), déplacement entre disques sans perte, panneau des transferts. Presse-papiers partagé avec l'Explorateur de Windows.
- **Corbeille de Windows** : Suppr y envoie, jamais de suppression définitive ; la Corbeille se liste et se restaure depuis Peyl.
- **Aperçu en grand** (Espace) : PDF, images, vidéos, sons, DOCX, PPTX et XLSX dessinés par Peyl (sans Office), graphiques d'Office compris.
- **Accueil modifiable** : disques, dossiers connus, une carte par cours, fichiers modifiés récemment.
- **Lien avec [Norl](https://github.com/olprezv/Norl-versions)** : « Téléchargé depuis… », page d'origine ouverte dans Norl, téléchargements en cours affichés.

</details>

<details>
<summary><b>Téléchargements</b></summary>
<br>

- Rangés par **date d'arrivée** sur le disque (date de création), en groupes repliables ou en **journal**.
- Copies « (1) », « (2) » repliées sous l'original ; trait « dernière visite ».
- Carte sur l'accueil : téléchargements en cours, nouveaux, **doublons** au contenu identique (vérifiés octet par octet), vieux installeurs à ranger.

</details>

<details>
<summary><b>Index</b></summary>
<br>

- **Incrémental** : seuls les fichiers modifiés sont relus ; un watcher tient l'index à jour au fil de l'eau.
- **Résistant** : un arrêt brutal ne l'abîme pas, et la recherche marche pendant l'indexation.
- Plusieurs dossiers dans un même index ; emplacement de l'index réglable.
- Indexation en **priorité basse**, peu de threads, mémoire bornée.

</details>

<details>
<summary><b>Raccourcis</b></summary>
<br>

| Raccourci | Action |
| --- | --- |
| Alt+Maj+Espace | Fenêtre de recherche, depuis n'importe où (modifiable) |
| Ctrl+E (recherche) | Ouvrir le résultat dans l'explorateur |
| Ctrl+F, F3 | Chercher dans le dossier affiché |
| Espace | Aperçu en grand (↑ ↓ : fichier voisin, ← → : page) |
| Entrée | Ouvrir (un dossier : y entrer) |
| Ctrl+T, Ctrl+W, Ctrl+Tab | Nouvel onglet, fermer, onglet suivant |
| Alt+← / Alt+→ / Alt+↑ | Précédent / suivant / dossier parent |
| Alt+Début | Accueil |
| Ctrl+L, Alt+D | Modifier le chemin |
| Ctrl+C / Ctrl+X / Ctrl+V | Copier / couper / coller (sans jamais écraser) |
| Ctrl+Maj+C | Copier le chemin |
| Ctrl+Maj+N | Nouveau dossier |
| F2 | Renommer |
| Suppr | Envoyer à la Corbeille |
| Ctrl+H | Afficher les fichiers cachés |
| Ctrl+A | Tout sélectionner |
| F5 | Actualiser |

</details>

<details>
<summary><b>Données et réglages</b></summary>
<br>

Tout est dans `%LOCALAPPDATA%\IndexFiles\` :

- `settings.json` : dossiers indexés, exclusions, OCR, raccourci, lancement au démarrage ;
- `index\` : l'index (son emplacement est réglable) ;
- `home.json` : l'accueil ;
- `vignettes\` : le cache des vignettes (256 Mo au plus).

</details>

## Sous le capot

Le projet est aussi une vitrine technique : le cœur du moteur est **écrit de zéro**, sans
Tantivy, Lucene, Meilisearch ni SQLite FTS. Les seules bibliothèques lisent des formats de
fichiers.

<details>
<summary><b>Le moteur</b></summary>
<br>

- **Index inversé** sur disque, compressé (deltas + varint, CRC32), en segments fusionnés par niveaux ; manifeste écrit de façon atomique.
- **Analyse** : tokenisation, minuscules, accents, mots vides, racinisation Snowball française et anglaise traduite à la main, détection de la langue.
- **Classement BM25**, phrases par les positions, tolérance aux fautes par un **automate de Levenshtein** parcouru sur le vocabulaire.
- **Catalogue des noms** compact en mémoire (228 000 fichiers en 11 Mo), aussi écrit sur le disque pour d'autres programmes.
- **FFI Windows écrite à la main** (watcher, Corbeille, vignettes, `Windows.Data.Pdf`, presse-papiers) dans un seul fichier, `core/src/watch/win32.rs` ; `unsafe` interdit partout ailleurs.

</details>

<details>
<summary><b>Quelques mesures</b></summary>
<br>

Portable i5-12450H, corpus synthétique de 20 003 fichiers (notes, code, PDF, DOCX, PPTX,
journaux). Détail dans `docs/jalon7.md` à `docs/jalon9.md`.

| mesure | résultat |
|---|---|
| première indexation, 20 003 fichiers, 3 threads | 18 à 22 s |
| passe sans changement | 0,5 s |
| pic de mémoire pendant l'indexation | ~250 Mo |
| mémoire après ouverture de l'index | 30 Mo |
| mot très fréquent (9 833 résultats) | 0,47 ms |
| `iterator` dans la doc de Rust (65 910 fichiers) | 0,7 ms |
| recherche approchée sur 198 000 termes | 4 à 5 ms |

</details>

<details>
<summary><b>Organisation du dépôt</b></summary>
<br>

```
crates/
  core/    indexfiles-core : la bibliothèque (extraction, analyse, index, requêtes, explorateur)
  cli/     indexfiles      : ligne de commande
  app/     indexfiles-app  : l'application Tauri 2 (engine.rs et explorer.rs sans Tauri)
  bench/   indexfiles-bench: corpus synthétique et mesures
ui/        interface Vue 3 (Vite), embarquée dans l'application
docs/      architecture.md et une explication par jalon (jalon2.md … jalon24.md)
tests/fixtures/   fichiers des tests d'intégration
```

Le nom affiché est Peyl ; le code garde son nom d'origine, IndexFiles.

</details>

<details>
<summary><b>Compiler, tester, ligne de commande</b></summary>
<br>

```
cargo build
cargo test --workspace

cargo run -q -p indexfiles-cli -- index <dossier>... [--ocr] [--index-dir D]
cargo run -q -p indexfiles-cli -- watch <dossier>...
cargo run -q -p indexfiles-cli -- search "fourier -brouillon type:pdf" [--scores]
cargo run -q -p indexfiles-cli -- stats

# Application (depuis ui/)
npm install
npm run app       # compile l'interface et lance l'application
npm test          # tests de l'interface
```

Pour des essais, passer `--index-dir` (CLI) ou définir `INDEXFILES_DATA_DIR` (application)
vers un dossier temporaire, pour ne pas toucher à l'index réel. Chaque choix est expliqué
jalon par jalon dans `docs/`, à commencer par `docs/architecture.md`.

</details>

## Questions

<details>
<summary><b>Rien ne part vraiment sur Internet ?</b></summary>
<br>

Peyl n'ouvre aucune connexion, et ses pages non plus (politique de sécurité stricte, aucun
serveur local). Une réserve : le moteur WebView2 de Microsoft, qui dessine la fenêtre, contacte
lui-même un serveur de Microsoft, et les réglages de Chromium ne le coupent pas (voir
`docs/jalon6.md`, section 9.3). Ce n'est pas Peyl qui le demande, et rien de tes fichiers ni de
tes recherches n'y passe : seules la page de Peyl et ses commandes circulent, à l'intérieur du PC.

Pour couper aussi cette connexion, bloque les connexions sortantes de `msedgewebview2.exe` dans le
pare-feu de Windows. Attention : la règle touche toutes les applications qui utilisent WebView2
(Teams, Widgets…), pas seulement Peyl.

</details>

<details>
<summary><b>Pourquoi Windows affiche un avertissement (SmartScreen) ?</b></summary>
<br>

L'installeur n'est pas signé : la signature de code est payante. Cliquer sur
**Informations complémentaires**, puis **Exécuter quand même**.

</details>

<details>
<summary><b>Et sur Mac ou Linux ?</b></summary>
<br>

Non : l'explorateur s'appuie sur Windows (Corbeille, vignettes, watcher). Le moteur
(`indexfiles-core`) et la ligne de commande compilent sous Linux, où la CI les teste.

</details>

<details>
<summary><b>Ce qui ne marche pas encore</b></summary>
<br>

- Pas de version publiée : l'installeur se construit depuis le dépôt.
- La recherche par nom ne couvre que les dossiers indexés, pas tous les disques.
- Tesseract n'est pas fourni : l'OCR demande de l'installer à part.

</details>

<details>
<summary><b>Désinstaller</b></summary>
<br>

Paramètres Windows → Applications → Applications installées → Peyl → Désinstaller. Les
données de `%LOCALAPPDATA%\IndexFiles` restent : les supprimer à la main pour tout effacer.

</details>

## In English

Peyl is a file explorer for Windows 11 that searches **inside** your files: PDFs page by
page, Word, PowerPoint, Excel, notes, code and scanned documents (OCR), with typo tolerance,
in under a millisecond. Everything stays on your disk: no account, no telemetry, and Peyl itself opens no network connection (the
WebView2 runtime that draws the window may contact Microsoft on its own: see Questions).
The search engine (inverted index, tokenizer, stemmers, BM25, Levenshtein automaton,
on-disk format) is written from scratch in Rust; the app uses Tauri 2 and Vue 3. The
interface is in French. No release yet: build the installer with `npm run bundle` in `ui/`.

<br>

<p align="center">
  <img src="docs/readme/icone.png" alt="" width="64"><br>
  <sub>Peyl, développé dans le dépôt IndexFiles.</sub>
</p>
