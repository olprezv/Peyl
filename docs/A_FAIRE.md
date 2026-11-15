# À faire à la reprise (état au 2026-11-14, jalon 17 terminé)

Jalon 16 **terminé et commité** (`docs/jalon16.md`) :
- **performance** de l'explorateur, mesurée sur Téléchargements (`D:\Basics`, 515 fichiers) :
  vignettes demandées seulement quand le défilement se calme, un seul PDF rendu à la fois,
  images servies par les protocoles `ifimg`/`ifmedia` au lieu de base64 ; CPU d'un
  défilement complet : CPU −80 %, 44 vignettes au lieu de 515, mémoire privée −50 % ;
- **vue compacte** sans aperçu (4e bouton de la barre) ;
- **aperçu Office maison** (DOCX, PPTX, XLSX lus par IndexFiles, sans Office) ; **vidéos et
  sons** dans l'aperçu en grand ; vignettes oubliées à la Corbeille ;
- **lien avec Norl** : « Téléchargé depuis … · Ouvrir la page dans Norl » (flux
  `Zone.Identifier`), « Ouvrir dans Norl » (`.html`, `.url`), `indexfiles-app --search`.

300 tests verts. Installeur reconstruit
(`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`). Rien n'est en cours.

**Norl** (`D:\Code\Norl`, le navigateur de l'auteur) : commit sur la branche **locale**
`indexfiles` (téléchargements ouverts dans IndexFiles, mot-clé `!f` dans la palette,
réglage « Ouvrir avec IndexFiles ») ; 1784 tests et typecheck verts. **Ni poussée ni
fusionnée** : chez Norl, fusionner publie une version chez ses amis.

Jalons 14-15 (avant) : escalier d'intercalaires, grille de vignettes, aperçu en grand,
accueil éditable (maquettes : https://claude.ai/artifact/CPY4wTjis1Y771AXtRXgLo) ; deux
threads et cache disque des vignettes ; aperçu par les modules d'Office écarté.

Apparence vérifiée uniquement par des rendus hors écran (`tools/apercu-ui/rendre.sh`) :
**rien n'a été vu dans la vraie fenêtre de l'application**.

## Prochaine session
- **Jalon 18 commencé (2026-11-15), à reprendre UN PAR UN à la main** (demande de l'auteur :
  « tout d'un coup », puis sous-agents arrêtés faute de jetons). Quatre branches locales,
  chacune avec un seul commit `wip`, **non vérifié** (ni fmt, ni clippy, ni tests, ni
  `npm run build`), chacune dans un worktree sous `.claude/worktrees/agent-*` :
  - `jalon18-racines` (5 fichiers, store seulement : MANIFEST v3 avec `roots: Vec`, nouveaux
    segments à racine vide = chemins absolus, anciens lisibles ; reste : sync, watcher,
    catalogue, engine, réglages, interface, **emplacement de l'index** (copier, vérifier,
    puis supprimer), crochet NSIS, docs jalon2/jalon5) — **à fusionner en premier** ;
  - `jalon18-corbeille` (10 fichiers, le plus avancé : `core/src/recycle.rs` lecture des
    `$I`, `app/src/trash.rs`, `ui/src/explorer/RecycleBin.vue` ; restaurer sans écraser,
    jamais vider ni supprimer définitivement ; restait : main.rs) ;
  - `jalon18-presse-papiers` (8 fichiers : `core/src/clipboard.rs` DROPFILES, FFI
    presse-papiers dans win32.rs ; restait : api.ts et ExplorerApp.vue) ;
  - `jalon18-filtres-fenetre` (7 fichiers : `taille:` et `dans:` dans query/filter.rs et
    names.rs, `core/tests/filters.rs` ; restait : aide CLI et interface, puis **fenêtre de
    l'explorateur retenue** dans `<données>/fenetre.json`, pas encore commencée).
  - Méthode : pour chaque branche, `git diff main..jalon18-x`, relire, terminer, puis
    fmt/clippy/tests/`npm run build` dans le worktree (préparer : `cmd /c mklink /J
    ui\node_modules D:\Code\IndexFiles\ui\node_modules`, `npm run build` ; la retirer avant
    commit), fusionner dans `main`, écrire sa partie de `docs/jalon18.md`. Les consignes
    données aux agents (ne jamais lancer l'application, pas de nouvelle dépendance, pas de
    test sur la vraie Corbeille ni le vrai presse-papiers, apparence inchangée) restent
    valables. Supprimer les worktrees à la fin (`git worktree remove`).
- **Jalon 17 terminé (2026-11-14)** : `docs/jalon17.md`. Recherche par nom partout
  (catalogue en mémoire, fenêtre de recherche comprise ; clavier rendu à la barre après un
  clic) ; bouton Corbeille sur l'accueil ; vitesse d'ouverture : une image pour tous les
  dossiers ordinaires et icônes gardées sur le disque (Téléchargements, premier écran :
  176 → 29 ms après relance, 570 → 430 ms à froid, mesuré sur ce portable ; dessin dans la vraie fenêtre non vu).
  Installeur reconstruit. Rien n'est en cours.
- **Mesures** : le profil WebView2 (vue, onglets dans `localStorage`) est celui de
  l'application installée, même avec `INDEXFILES_DATA_DIR` ; `mesure-explorateur.ps1`
  impose la vue (`-Vue`). Faire fermer l'application installée avant de mesurer.
- Avis de l'auteur sur le jalon 16 : « bien plus rapide » ; Norl marche (un bogue de
  clavier de la fenêtre de recherche, corrigé au jalon 17). **Validés le 2026-11-14** :
  l'accueil en cartes par matière, l'ambiance « atelier » et l'apparence en général
  (« en soi ça me va »).
- Suite possible (sur demande seulement) : `docs/jalon16.md`, section 9 ; mesure par
  l'auteur si l'ouverture reste lente à l'écran (`docs/jalon17.md`, section 4.6).

## À faire par l'auteur
- **Réinstaller l'application** avec l'installeur du jalon 17
  (`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`, dans `D:\App\IndexFiles`,
  là où elle est installée), puis suivre `docs/jalon17.md`, section 6.
- **Deux onglets ajoutés par mes essais** (`D:\Basics`, `target\bench\gros`) dans
  l'explorateur installé : les fermer s'ils reviennent (`docs/jalon17.md`, section 4.1).
- **Dire si Téléchargements s'ouvre encore lentement à l'écran** : tout a été mesuré
  fenêtre cachée ; le dessin dans la vraie fenêtre n'a pas été vu (`docs/jalon17.md`,
  sections 4.6 et 6, étapes 7 et 8).
- **Norl** : essayer la branche `indexfiles` avec `npm run dev` dans `D:\Code\Norl`, puis
  décider de la PR (la fusionner la publie).
- **Essayer l'explorateur** (rien de visuel n'a pu être vu) : `docs/jalon11.md`,
  sections 8 et 10 (glisser-déposer, onglets, Ctrl+Tab, panneau des transferts, Chrome à la
  bonne page, VS Code à la bonne ligne), puis `docs/jalon10.md`, sections 13 et 15. Zone de notification → « Explorateur », Ctrl+E dans la fenêtre de recherche, ou
  `indexfiles-app --explorer <dossier>`. À regarder : liste virtuelle, menu contextuel,
  renommage (F2), confirmation de la Corbeille (Suppr), « Copier le chemin » (Ctrl+Maj+C,
  non essayé dans WebView2).
- **Deux fichiers de test sont dans ta Corbeille** (`indexfiles-test-corbeille-a.txt`,
  `indexfiles-test-corbeille b.txt`), déposés par le test `corbeille_vraie` : à vider.
- **Essayer la fenêtre** (rien de visuel n'a pu être vérifié, l'écran était utilisé) :
  `docs/jalon6.md`, section 15. D'abord avec `INDEXFILES_DATA_DIR` vers un dossier
  temporaire, puis sur tes vrais cours.
- **Décider pour WebView2** (`docs/jalon6.md`, sections 9.3 et 13) : le runtime de
  Microsoft ouvre une connexion vers `52.96.x.x:443` que les arguments de Chromium ne
  coupent pas. Il occupe aussi 329 Mo de mémoire (jalon 7, section 8.3).
- **Antivirus** (jalon 7, section 3) : la première lecture de chaque fichier est freinée
  par l'antivirus installé (24 min pour 66 000 fichiers HTML). Rien n'a été changé dans
  ses réglages ; une exclusion du dossier indexé serait un choix de sécurité à faire
  soi-même.
- Ouvrir depuis l'application un fichier au chemin de plus de 260 caractères (non vérifié :
  `explorer.exe` a ses propres limites).

## Questions réglées
- Jalon 16 : aperçu Office par lecture maison du ZIP/XML (pas d'Office lancé, pas de
  `v-html`) ; images par protocoles internes (`ifimg`, `ifmedia`) au lieu de base64 ; lien
  avec Norl par arguments de lancement seulement (aucun serveur local, aucun port) ; Norl
  modifié sur une branche locale, jamais poussée sans demande.
- Jalon 15 : « vas-y » compris comme les trois pistes du jalon 14 ; deux threads (pas
  plus : laptop modeste) ; cache disque dans le dossier de données, pas dans l'index ;
  aperçu Office écarté (processus Office laissés derrière lui).
- Jalon 14 : direction choisie sur maquettes (escalier d'intercalaires + grille de
  vignettes) ; vignettes et PDF demandés à Windows, sans dépendance ; fichiers dans le nuage
  jamais lus ; accueil dans `home.json`, à part des réglages ; format de l'index inchangé.
- Jalon 13 : refonte visuelle seulement (pas de nouvelle fonction), logique de
  l'explorateur gardée ; index rétrogradé, pas retiré ; polices de Windows seulement.
- Jalon 11 : copier/coller, bonne page, filtres, onglets et arbre, icônes ; pas plusieurs
  dossiers indexés. Programmes de « bonne page » détectés seuls (PDF : Chrome, `.md` : VS
  Code sur ce portable). Conflits : jamais d'écrasement, `x (2)`. Format inchangé.
- Jalon 10 : opérations sûres seulement (renommer, nouveau dossier, Corbeille ; pas de
  copier/coller) ; tous les lecteurs ; deuxième fenêtre. Format sur disque inchangé.
- OCR désactivé par défaut : gardé. Watcher : FFI `kernel32` à la main.
- Jalon 6 : extraits par relecture du fichier ; Tesseract non embarqué ; lancement au
  démarrage en option, désactivé par défaut.
- Jalon 7 : pas de profileur ni de dépendance nouvelle ; threads d'extraction = un quart
  des cœurs (1 à 4), 1 avec l'OCR ; format sur disque inchangé.
- Jalon 8 : vérification du CRC gardée complète à l'ouverture (pas de report en
  arrière-plan) ; analyse dans les threads d'extraction, résultats toujours remis dans
  l'ordre ; format sur disque inchangé.
- Jalon 9 : 64 fichiers en cours par thread (une interruption ne lit plus la file) ; essais
  sans gain retirés (longue file des tâches) ; format sur disque inchangé.

## Suite possible (sur demande)
- Après le jalon 12 : réglage « emplacement de l'index » (sur D:), taille de la fenêtre
  retenue, numéro de version (`docs/jalon12.md`, section 8).
- Jalon 13 possible : `docs/jalon11.md`, section 11 (plusieurs dossiers indexés,
  presse-papiers de Windows, miniatures, transferts visibles après réouverture, filtres
  `taille:` et `dans:`).
- Pistes de performance restantes : `docs/jalon9.md`, section 8 (analyse hors découpage,
  extraction des PDF, taille/date sur le thread appelant, phrases à mots fréquents).
- **Refaire les mesures sur une machine au repos** : les jalons 8 et 9 ont été mesurés sur
  un portable très chargé ; à 1 thread, le gain du jalon 9 n'a pas pu être établi.
- Mesurer l'indexation de la doc Rust (arrêtée faute de mémoire au jalon 8, pas relancée
  au jalon 9) : `docs/jalon9.md`, section 8.

## Pistes notées (plus tard)
- Jalon 11 (voir `jalon11.md`, section 8) : presse-papiers interne (pas `CF_HDROP`) ;
  tri « Type » par extension ; transferts invisibles après réouverture de la fenêtre ;
  arbre limité à 500 enfants affichés.
- Jalon 10 :
  - renommage : course **corrigée au jalon 11** (`MoveFileExW` sans remplacement) ;
  - boîte « supprimer définitivement ? » de Windows sans fenêtre parente : peut s'ouvrir
    derrière l'explorateur ;
  - taille de la fenêtre de l'explorateur non retenue (icônes de Windows : faites au
    jalon 11).
- Jalon 3 : fautes dans le suffixe (`convolutoin`) ; WAND.
- Jalon 4 : 70 pages scannées sur 337 dans un encodage non géré (CCITT/JBIG2 ?) ; OCR des
  images incluses dans les DOCX/PPTX ; en-têtes et pieds de page DOCX ; images à
  l'envers (180°).
- Jalon 5 :
  - clés sans accents « périmées » après suppression (voir `jalon5.md`, section 14) ;
  - `fusion_pendant_les_modifications` n'est qu'un test de fumée ;
  - mise à niveau d'un vrai index au format 1 jamais essayée.
- Jalon 6 :
  - extraits : extraire une seule page d'un PDF au lieu de tout le document ;
  - montrer la meilleure occurrence, pas la première ;
  - plusieurs dossiers indexés (changement du manifeste) ;
  - installeur NSIS jamais construit ;
  - redimensionnement d'une fenêtre sans bordure non vérifié.
