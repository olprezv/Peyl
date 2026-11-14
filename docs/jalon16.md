# Jalon 16 : performance de l'explorateur, vue compacte, aperçus maison, lien avec Norl

Demandes de l'auteur (2026-11-14) :

1. « en ouvrant l'explorateur dans Téléchargements, ça a lag » : **un gros travail
   d'optimisation** ;
2. « une option pour ne pas avoir d'aperçu et donc voir beaucoup plus de fichiers d'un
   coup » ;
3. « link à un certain niveau l'explorateur de fichiers avec le navigateur dans
   `D:/Code/Norl` » ;
4. pour l'aperçu Office : « il n'y a pas de manière simple et peu coûteuse en RAM ? » ;
5. les pistes de `docs/jalon15.md`, section 7 : « ça me va » (vidéos et sons dans l'aperçu,
   nettoyage du cache des vignettes à la Corbeille).

Tout est fait. Pour Norl, les changements sont commités sur une **branche locale** de son
dépôt (`indexfiles`), ni poussée ni fusionnée : chez Norl, fusionner, c'est publier une
version chez tes amis (section 6.3).

Aucune dépendance nouvelle, ni dans IndexFiles ni dans Norl. Aucun appel réseau. Format de
l'index inchangé.

## 1. D'où venait le ralentissement (mesuré, pas deviné)

Téléchargements, sur ce portable, c'est `D:\Basics` : 515 fichiers, dont 240 PDF.

**Les outils de mesure ajoutés** (seulement avec `INDEXFILES_TRACE=1`) :

- la trace est datée depuis le lancement (`[indexfiles +1460 ms] …`) ;
- l'interface écrit dans la trace ses **tâches longues** (plus de 50 ms : l'interface ne
  répond plus), le temps d'affichage d'un dossier, et, avec `INDEXFILES_PERF=defile`, un
  **défilement automatique** de haut en bas avec le pire écart entre deux pas
  (`ui/src/perf.ts`, commandes `perf_mode` et `perf_log`) ;
- `tools/mesure-explorateur.ps1` lance l'application cachée sur un dossier, avec un
  dossier de données temporaire, et donne le CPU consommé, la mémoire (pointe, fin,
  privée) et le nombre de vignettes produites. Rien n'est capturé à l'écran.

**Ce que les mesures ont montré** :

- Le Rust n'y est pour rien : lister `D:\Basics` prend **moins d'une milliseconde**
  (`indexfiles-bench browse`), et l'affichage du dossier par la page **55 à 90 ms**.
- Le défilement en JavaScript est fluide : pire écart 22 ms, aucun à-coup de plus de
  50 ms.
- Mais **pendant un défilement de haut en bas, les 515 vignettes étaient produites**,
  y compris celles des tuiles restées visibles une fraction de seconde. Le moteur PDF de
  Windows rend chaque page sur ses propres threads, en priorité normale (pas sur nos
  threads de basse priorité), et en rendait deux à la fois. Résultat : **26,5 s de CPU en
  25 s**, plus d'un cœur occupé en continu. Sur un portable modeste, c'est ce qui fait
  ramer toute la fenêtre.
- Chaque vignette arrivait en **base64 dans du JSON** (25 Ko en moyenne, jusqu'à 115 Ko),
  puis restait en chaîne dans une `Map` réactive de Vue. L'aperçu en grand d'une **photo**
  l'envoyait même **en entier** en base64 (une photo de 5 Mo : 7 Mo de texte).

## 2. Les optimisations

| # | Changement | Où |
|---|------------|----|
| 1 | Les vignettes ne sont demandées que **quand le défilement se calme** (100 ms sans défiler) ; chaque demandeur (grille, accueil, aperçu) redonne tout ce qu'il montre, et ce qu'il ne montre plus est **retiré de la file avant d'être fait** | `Grid.vue`, `thumbs.ts` |
| 2 | **Un seul PDF rendu à la fois** (le moteur PDF de Windows prend plusieurs cœurs) ; les autres types continuent sur le second thread | `thumbs.rs` (`Queue::take`) |
| 3 | Vignettes à la **taille affichée** (cadre × densité de l'écran, arrondie au pas de 32) au lieu de 256 px fixes | `thumbs.ts` (`requestSize`) |
| 4 | Les images passent par un **protocole de l'application** (`http://ifimg.localhost/<id>.png`) au lieu de base64 dans le JSON : la WebView charge et décode l'image (hors du fil principal, `decoding="async"`) ; la page ne garde que l'adresse | `main.rs`, `thumbs.rs` |
| 5 | Les photos, vidéos et sons de l'aperçu passent par un second protocole (`http://ifmedia.localhost`), **par morceaux** (`Range`) | `media.rs` |
| 6 | Pendant une rafale de changements sur le disque (un téléchargement qui écrit dans le dossier affiché), **au plus une relecture du dossier par seconde** ; avant, une relecture complète 50 ms après chaque changement | `ExplorerApp.vue` |
| 7 | Le cache mémoire du Rust passe de 40 à 24 Mo (des octets PNG, plus du base64) | `thumbs.rs` |

**Mesures** (application release, `D:\Basics`, cache des vignettes vide, 25 s au total).
Avec défilement automatique de toute la liste en 6,4 s ; le défilement de mesure envoie
un événement `scroll` à chaque pas, comme une vraie fenêtre (une fenêtre cachée ne les
livre que de loin en loin, ce qui faussait mes premières mesures) :

| Défilement complet | Jalon 15 | Jalon 16 |
|---|---:|---:|
| CPU de l'application | 21,5 à 26,5 s | **4,1 s** (−80 %) |
| Vignettes produites | 515 (toutes) | **44** (premier et dernier écran) |
| Mémoire privée à la fin | 172 Mo | **86 Mo** (−50 %) |
| Pointe de mémoire | 258 Mo | **178 Mo** |
| Pire écart entre deux pas du défilement | 24 ms | 19 ms |

Ouverture du dossier, sans défiler :

| Ouverture | Jalon 15 | Jalon 16 |
|---|---:|---:|
| Affichage du dossier par la page | 70 ms | 68 ms |
| Premier écran de vignettes complet (25), après l'affichage | 594 ms | 574 ms |
| CPU sur 20 s | 1,4 s | 1,5 s |

La règle « un seul PDF à la fois » ne ralentit donc pas l'ouverture : les vignettes plus
petites compensent. Ces mesures n'expliquent pas un ralentissement **à la seule
ouverture** : c'est le défilement qui faisait exploser le CPU (et, pendant un
téléchargement en cours dans le dossier, les relectures en rafale). La version que tu as
installée n'est peut-être pas celle du jalon 15 (aucun dossier de vignettes n'existait
dans `%LOCALAPPDATA%\IndexFiles`) : la base de comparaison est le jalon 15, pas forcément
ce que tu as vu.

**Vérifié dans la vraie WebView2** (application cachée, trace) : la vignette est bien
chargée par le protocole (`ifimg aa2b68f21a52c759.png : 2085 octets`), CSP comprise.

### 2.1 Les deux protocoles

Tauri 2 sait enregistrer un protocole asynchrone. Sous Windows, WebView2 le présente comme
`http://<nom>.localhost` et l'intercepte **dans le processus** : pas de socket, pas de DNS,
exactement comme le pont `ipc.localhost` déjà utilisé. Les arguments qui coupent le réseau
de WebView2 sont inchangés.

- **`ifimg`** sert les vignettes et pages de PDF **déjà faites**, par identifiant :
  l'empreinte FNV-1a de leur clé (la même qui nomme le fichier du cache disque). Un
  identifiant qui n'est pas 16 chiffres hexadécimaux est refusé ; une image sortie du
  cache mémoire est relue sur le disque ; sinon `404`, et la page la redemande (`@error`).
  `Cache-Control: no-store` : rien dans le cache HTTP de la WebView, pour que « Vider » et
  la Corbeille retirent vraiment tout (le Rust garde 24 Mo d'images en mémoire).
- **`ifmedia`** sert les fichiers **que l'interface a demandé à montrer** : la commande
  `media_url(path)` donne un jeton (les 64 derniers sont gardés), et seul un jeton donné
  ouvre un fichier. Seulement des photos, vidéos et sons (liste fermée d'extensions, pas
  de SVG), jamais un fichier dans le nuage (il serait téléchargé). Les requêtes `Range`
  sont servies par morceaux de 4 Mo au plus, en `no-store` (aucune copie de tes fichiers
  dans le cache de la WebView). Il sert aussi les images tirées d'un document
  Office (« blobs » en mémoire, 48 Mo au plus).
- La CSP (`crates/app/tauri.conf.json`) ne s'ouvre qu'à ces deux origines :
  `img-src 'self' data: http://ifimg.localhost http://ifmedia.localhost` et
  `media-src http://ifmedia.localhost`.

## 3. La vue compacte (sans aperçu)

Un quatrième bouton dans la barre de l'explorateur, à côté de « Grandes vignettes »,
« Petites vignettes » et « Liste détaillée » : **la vue compacte**. Une ligne de 30 px par
fichier (icône et nom), **en colonnes** sur toute la largeur : à 1120 px de large, trois
colonnes d'une vingtaine de lignes, soit une soixantaine de fichiers d'un coup sans
défiler. Aucune vignette n'est demandée dans cette vue. Le choix est retenu comme les
autres.

C'est la même grille virtuelle (`Grid.vue`, `tiles="compact"`) avec d'autres dimensions :
sélection, clavier (les flèches se déplacent dans la grille, comme en vignettes),
renommage, glisser-déposer et menu contextuel marchent pareil. Le réglage
« Vignettes pour tous les fichiers » coupé reste possible pour les autres vues.

## 4. L'aperçu Office maison (DOCX, PPTX, XLSX)

**La réponse à la question 4 : oui.** Un DOCX, un PPTX ou un XLSX est une archive ZIP de
fichiers XML. L'indexeur les lit déjà depuis le jalon 4, avec un lecteur ZIP et un lecteur
XML **écrits dans ce dépôt** (sans DTD, donc sans attaque XXE ni « milliard de rires »).
Le nouveau module `crates/core/src/extract/document.rs` en tire un **document structuré** :

- **Word** : titres (styles `Title`, `Heading1…6`, et leurs noms français `Titre1…`),
  paragraphes avec **gras, italique, souligné**, listes avec leur niveau, tableaux,
  images ;
- **PowerPoint** : une section par diapositive **dans l'ordre d'affichage** (celui de
  `presentation.xml`, pas celui des noms de fichiers), le titre de la diapo, ses
  paragraphes et puces (`<a:buNone/>` respecté), ses tableaux et images ; les numéros de
  diapo (`<a:fld>`) et le texte en double (`<mc:Fallback>`) sont ignorés ;
- **Excel** : une section par feuille (8 au plus), un tableau de ses cellules (300 lignes
  et 30 colonnes au plus), chaînes partagées et texte riche compris. Les valeurs sont
  **brutes** : une date reste son numéro de série, faute de lire les formats.

**Pas de HTML** : le Rust rend des blocs (`Heading`, `Paragraph`, `Table`, `Image`), et
`ui/src/explorer/OfficeView.vue` les dessine par l'interpolation de Vue, **jamais par
`v-html`**. Un document piégé ne peut donc rien injecter dans la page. Les images
(PNG, JPEG, GIF, BMP, WebP) passent par le protocole `ifmedia` ; les dessins EMF/WMF de
Windows, que la WebView ne sait pas afficher, sont comptés et signalés.

**À l'écran** : un document Word est une feuille blanche (même en thème sombre) ; une
présentation, des diapositives 16:9 l'une sous l'autre, numérotées ; un classeur, une
grille avec en-têtes de lignes (1, 2…) et de colonnes (A, B…) et des onglets de feuilles.

**Ce que ça coûte** : le fichier est lu une fois en mémoire (64 Mo au plus), l'aperçu
garde au plus 3 000 blocs, 300 000 caractères et 40 images de 8 Mo. Rien n'est lancé :
pas de Word ni de PowerPoint invisibles (le problème du jalon 15).

**Ce que ce n'est pas** : la mise en page exacte (polices, marges, colonnes, positions des
formes sur une diapositive). Le texte, les titres, les listes, les tableaux et les images
sont là ; les zones de texte d'un DOCX sont lues (comme un paragraphe à part), mais les
notes de bas de page et de fin, les en-têtes et les pieds de page ne sont pas montrés. Entrée ouvre toujours le
fichier dans son programme.

## 5. Vidéos et sons dans l'aperçu en grand

Espace sur une vidéo (`mp4`, `m4v`, `webm`, `mov`) ou un son (`mp3`, `m4a`, `aac`, `wav`,
`ogg`, `opus`, `flac`) : un lecteur avec ses commandes, servi par `ifmedia`, par morceaux.
On peut avancer dans une vidéo sans qu'elle soit chargée en entier. Une vidéo dont WebView2
ne connaît pas le codage (un `.mov` en HEVC, par exemple) le dit, et Entrée ouvre le
fichier dans son programme. Les MKV et AVI ne sont pas proposés à la lecture : ils
gardent leur vignette.

**Nettoyage du cache à la Corbeille** (autre piste du jalon 15) : quand l'explorateur met
des fichiers à la Corbeille, leurs vignettes et pages sont oubliées en mémoire et
**retirées du cache disque**, en arrière-plan (`Thumbnails::forget_files`). Un dossier mis
à la Corbeille emporte les images de tout ce qu'il contenait. Le cache disque
ne connaît les chemins que par la clé écrite dans chaque fichier : on ne lit que les
en-têtes.

## 6. Le lien avec Norl

Norl est le navigateur de l'auteur (Electron, `D:\Code\Norl`, installé dans
`D:\App\Norl`). Le lien passe par **des lancements de programme avec des arguments**, dans
les deux sens. Chaque application est à instance unique : une seconde instance passe la
demande à la première. Rien ne passe par le réseau, aucun port n'est ouvert, et aucun
serveur local n'est nécessaire.

### 6.1 Depuis IndexFiles

- **Trouver Norl** : par la liste « Applications installées » de Windows (registre de
  l'utilisateur, nom affiché « Norl … », valeur `DisplayIcon`). FFI en lecture seule vers
  `advapi32` (`RegOpenKeyExW`, `RegEnumKeyExW`, `RegGetValueW`, `RegCloseKey`) dans
  `win32.rs`. Le résultat est gardé 30 secondes. Module `crates/core/src/web.rs`.
- **« Téléchargé depuis moodle.myefrei.fr »** : un navigateur (Norl, Chrome, Edge) écrit
  dans le flux NTFS `Zone.Identifier` de chaque fichier téléchargé l'adresse du fichier
  (`HostUrl`) et celle de la page d'où il vient (`ReferrerUrl`). IndexFiles lit ces deux
  lignes, seulement si ce sont des adresses `http(s)` sans espace ni caractère de
  contrôle, et l'aperçu en grand affiche le site avec un lien **« Ouvrir la page dans
  Norl »**. Le menu contextuel a aussi « Page d'origine (moodle…) dans Norl ». Sur ce
  portable, les PDF de `D:\Basics` venus de Moodle ont bien ce flux.
- **« Ouvrir dans Norl »** pour une page `.html`/`.htm` et pour un raccourci Internet
  `.url` (sa ligne `URL=`, seulement en `http(s)`), dans l'aperçu et le menu contextuel.
  Norl accepte exactement ces deux formes en argument (`linkFromArgv`).
- Sans Norl installé, une adresse s'ouvre dans le navigateur par défaut de Windows, et une
  page `.html` dans son programme associé.
- **`indexfiles-app --search "texte"`** : la fenêtre de recherche s'ouvre, remplie, prête.
  Si l'application n'était pas lancée, le texte attend que la fenêtre soit prête
  (`take_search`).

### 6.2 Depuis Norl (branche `indexfiles` de son dépôt)

- **« Afficher dans le dossier »** d'un téléchargement ouvre l'explorateur d'IndexFiles,
  **fichier sélectionné** (`indexfiles-app --explorer <fichier>`), et **« Ouvrir le
  dossier »** ouvre le dossier des téléchargements dans IndexFiles. Si IndexFiles n'est pas
  installé, ou si le lancement échoue, c'est l'Explorateur de Windows, comme avant.
- **Réglage** dans `norl://settings`, section Téléchargements : « Ouvrir avec IndexFiles »
  (activé par défaut). Le champ `downloads.openWithIndexFiles` a une valeur par défaut :
  un ancien `settings.json` reste lisible, comme l'exige la règle de Norl.
- **Palette** : `!f texte` (ou `!fichiers texte`) affiche « Chercher « texte » dans tes
  fichiers · IndexFiles » en tête ; Entrée ouvre la recherche d'IndexFiles. Un mot-clé `f`
  que tu aurais défini dans les réglages passe avant. La ligne n'apparaît que si IndexFiles
  est installé.
- IndexFiles est trouvé par `reg query` sur la clé `IndexFiles` de son installeur, et
  lancé **sans shell** (chaque argument passé tel quel). Module `src/main/indexfiles.ts`,
  tests `tests/indexfiles.test.ts`.
- Le lancement d'IndexFiles attend l'événement `spawn` (ou `error`) : s'il échoue, c'est
  l'Explorateur de Windows.
- Vérifié comme le fait sa CI : `npm run typecheck`, `npm test` (1784 tests, dont les 3
  nouveaux) et `npm run build` verts.
- Ta copie de Norl est **revenue sur `main`** (ton `npm run update` l'attend) ; les deux
  commits sont sur la branche `indexfiles`.

### 6.3 Ce qu'il te reste à faire pour Norl

La branche **n'est ni poussée ni fusionnée**. Fusionner une PR de Norl la publie chez tous
ceux qui l'ont installé : c'est ta décision. Le README de Norl demande d'**essayer avant**
avec `npm run dev` (profil séparé `%APPDATA%\Norl-dev`). La description de PR est prête
dans le message du commit, section « Nouveautés ».

## 7. Tests

**IndexFiles : 300 tests verts** (281 au jalon 15), 4 ignorés (sondes manuelles), clippy
sans avertissement. Nouveaux :

- `document` : structure d'un DOCX (titre, gras, puce, tableau, image, EMF signalé, rien
  de `<mc:Fallback>`), ordre et puces d'un PPTX (`<a:fld>` ignoré), feuille XLSX (chaînes
  partagées, texte riche, booléens, ligne vide de la fin), limites et fichiers abîmés, les
  deux vraies fixtures Office ;
- `media` : plages `Range` (débuts, fins, suffixes, fichier vide, hors limites, découpage
  en morceaux), seuls les jetons donnés ouvrent un fichier (un chemin `../` est refusé),
  réponses 206/200/416/404 ;
- `web` : `Zone.Identifier` (adresses non web refusées : `javascript:`, `about:`, espaces),
  hôtes, recherche d'un programme installé, raccourcis `.url` (un `file:` est refusé),
  commande sans shell, **le vrai flux NTFS écrit puis relu** ;
- `thumbs` : un seul PDF à la fois (et un autre fichier pendant ce temps), images servies
  par identifiant, relues du disque par un service neuf, oubliées à la Corbeille ;
- `document` : une zone de texte dans un paragraphe ne l'écrase plus ;
- `thumbs` : un dossier mis à la Corbeille emporte les images de ses fichiers, pas celles
  d'un voisin au nom proche (`TD` et `TD2`) ;
- `document` (application) : vue des fixtures, blocs étiquetés pour l'interface, images
  servies en blob.

**Rendus hors écran** (`tools/apercu-ui/rendre.sh`, faux pont étendu, données inventées),
dans `target/apercu-ui/` : `j16-compact.png` (vue compacte), `j16-docx.png`,
`j16-pptx.png` (une diapositive de 20 puces, qui s'allonge au lieu d'être coupée),
`j16-xlsx.png`, `j16-pdf-origine.png` (« Téléchargé depuis … · Ouvrir la page dans
Norl »). Ces nouveaux visuels **n'ont pas été validés sur maquette** (la règle des
jalons 13-14) : à juger dans la vraie fenêtre.

**Vérifié dans la vraie application** (cachée, trace) : le protocole `ifimg` (une vignette
chargée par la WebView2), et les mesures de la section 2.

**Pas essayé dans la vraie application** (seulement par les tests et les rendus hors
écran) : le protocole `ifmedia` (l'aperçu des photos en dépend désormais), la lecture des
vidéos et des sons, l'aperçu Office, la vue compacte, `--search`, et les deux sens du lien
avec Norl.

## 8. Comment tester

1. Installer le nouvel installeur (`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`,
   `docs/jalon12.md`, section 5).
2. **Téléchargements** en grandes vignettes : faire défiler vite de haut en bas. La
   fenêtre doit rester fluide, et les vignettes n'arriver qu'une fois le défilement arrêté.
   Le Gestionnaire des tâches doit montrer bien moins de CPU qu'avant.
3. **Vue compacte** (4e bouton de la barre) : beaucoup de fichiers d'un coup, en colonnes ;
   flèches, sélection, F2, glisser-déposer.
4. **Espace** sur un `.docx`, un `.pptx`, un `.xlsx` : le contenu, sans Word. Sur une
   vidéo `.mp4` et un `.mp3` : un lecteur. Sur une photo : l'image entière.
5. **Un PDF venu de Moodle** dans `D:\Basics` : sous son nom, « Téléchargé depuis … ·
   Ouvrir la page dans Norl ». Clic droit : « Page d'origine ».
6. **Norl** (après essai de la branche avec `npm run dev` dans `D:\Code\Norl`) :
   télécharger un fichier, « Afficher dans le dossier » : IndexFiles s'ouvre, fichier
   sélectionné. Palette : `!f intégrale`.
7. Mettre un fichier à la Corbeille, puis regarder la taille du cache dans les réglages :
   ses vignettes sont parties.

## 9. Ce qui n'a pas été fait (et la suite proposée)

- **Mesurer dans une vraie fenêtre** le défilement (section 2) : seul toi peux le voir.
- L'aperçu Office ne place pas les formes d'une diapositive à leur position, et ne lit pas
  les formats de nombres et de dates d'Excel.
- Pas de lecture des formats vidéo que WebView2 ne connaît pas (MKV, AVI).
- Norl : la page `norl://downloads` pourrait montrer pour chaque fichier « Ouvrir dans
  IndexFiles » ; IndexFiles pourrait proposer « Rechercher sur le web » pour un nom de
  fichier. Non faits, à décider.
- Pistes toujours ouvertes : `docs/jalon11.md`, section 11 et `docs/jalon12.md`, section 8.
