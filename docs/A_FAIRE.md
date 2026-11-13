# À faire à la reprise (état au 2026-11-13)

Jalon 9 **terminé et commité** : profil de l'analyse, détection de langue deux fois plus
rapide, découpage ASCII, cache de mots compact (presque deux fois moins de mémoire), file de
64 fichiers par thread, positions sautées sans être décodées, interruption rapide. Les 229
tests passent. L'explication et les mesures sont dans `docs/jalon9.md` (jalons 7 et 8 :
`docs/jalon7.md`, `docs/jalon8.md`). Rien n'est en cours.

## À faire par l'auteur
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
- Dire quels lecteurs PDF et éditeurs tu utilises, si tu veux l'ouverture « à la bonne
  page ou ligne ».

## Questions réglées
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
- **Décidé le 2026-11-13 : le prochain jalon (10) sera l'explorateur de fichiers.** À
  planifier au début de la prochaine session.
- Objectif long terme : un **explorateur de fichiers**, pas seulement un moteur.
- Pistes de performance restantes : `docs/jalon9.md`, section 8 (analyse hors découpage,
  extraction des PDF, taille/date sur le thread appelant, phrases à mots fréquents).
- **Refaire les mesures sur une machine au repos** : les jalons 8 et 9 ont été mesurés sur
  un portable très chargé ; à 1 thread, le gain du jalon 9 n'a pas pu être établi.
- Mesurer l'indexation de la doc Rust (arrêtée faute de mémoire au jalon 8, pas relancée
  au jalon 9) : `docs/jalon9.md`, section 8.

## Pistes notées (plus tard)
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
