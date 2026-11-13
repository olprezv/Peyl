# À faire à la reprise (état au 2026-11-13)

Jalon 8 **terminé et commité** : analyse dans les threads d'extraction, rang des chemins
pour les égalités de score, CRC en slicing-by-16 (ouverture 2,8 fois plus rapide), postings
écrits au fil de l'eau. Les 224 tests passent. L'explication et les mesures sont dans
`docs/jalon8.md` (le jalon 7 dans `docs/jalon7.md`). Rien n'est en cours.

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

## Suite possible (sur demande)
- Objectif long terme : un **explorateur de fichiers**, pas seulement un moteur.
- Pistes de performance restantes : `docs/jalon8.md`, section 7 (pic de mémoire à 3
  threads dû aux caches d'analyse, file bloquée par un gros fichier, taille/date sur le
  thread appelant, rangs des chemins calculés en arrière-plan).
- Mesurer l'indexation de la doc Rust avec le jalon 8 (arrêtée faute de mémoire) :
  `docs/jalon8.md`, section 6.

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
