# À faire à la reprise (état au 2026-11-14)

Jalon 15 **terminé et commité** (`docs/jalon15.md`) : vignettes faites par deux threads
(file à deux étages, pages de PDF d'abord), cache des vignettes sur le disque
(`<données>/vignettes`, 256 Mo, « Vider » dans les réglages) : la vignette d'un PDF passe
de 192 ms à 2 ms au lancement suivant. **Aperçu Office écarté** après une sonde : les
modules d'aperçu d'Office lancent Word/PowerPoint invisibles ; `WINWORD.EXE` (186 Mo) est
resté ouvert, le `.docx` a été refusé (`0x80004005`), seul le `.pptx` s'est affiché. Le
Word laissé par la sonde a été arrêté. 281 tests verts. Installeur reconstruit
(`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`). Rien n'est en cours.

Jalon 14 (avant) : escalier d'intercalaires, grille de vignettes, aperçu en grand, accueil
éditable, ambiance « atelier » (`docs/jalon14.md` ; maquettes :
https://claude.ai/artifact/CPY4wTjis1Y771AXtRXgLo).

Apparence vérifiée uniquement par des rendus hors écran (`tools/apercu-ui/rendre.sh`) :
**rien n'a été vu dans la vraie fenêtre de l'application**.

## Prochaine session
- Attendre l'avis de l'auteur sur la vraie fenêtre. **Pas encore validés** : l'accueil en
  cartes par matière (planche « 1 bis ») et l'ambiance « atelier ».
- **Décision à prendre par l'auteur** (`docs/jalon15.md`, section 4) : aperçu natif pour
  les modules de Windows seulement (texte, polices, RTF, courriels), ou aperçu Office en
  option désactivée par défaut, ou rien.
- Suite possible (sur demande seulement) : `docs/jalon15.md`, section 7.

## À faire par l'auteur
- **Réinstaller l'application** avec l'installeur du jalon 15 (`docs/jalon12.md`,
  section 5 ; choisir `D:\Programs\IndexFiles`), puis suivre `docs/jalon14.md`, section 9,
  et `docs/jalon15.md`, section 6. L'installeur n'a pas été lancé pendant le jalon.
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
