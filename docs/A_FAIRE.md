# À faire à la reprise (état au 2026-11-12)

Jalon 6 **terminé et commité** : l'application Tauri (`crates/app`, `ui/`). Les 208 tests
passent. L'explication est dans `docs/jalon6.md`. Rien n'est en cours.

## À faire par l'auteur
- **Essayer la fenêtre** (rien de visuel n'a pu être vérifié, l'écran était utilisé) :
  `docs/jalon6.md`, section 15. D'abord avec `INDEXFILES_DATA_DIR` vers un dossier
  temporaire, puis sur tes vrais cours.
- **Décider pour WebView2** (`docs/jalon6.md`, sections 9.3 et 13) : le runtime de
  Microsoft ouvre une connexion vers `52.96.x.x:443` que les arguments de Chromium ne
  coupent pas. L'application et la page n'en font aucune (journal réseau à l'appui).
  Options :
  - l'accepter et le documenter ;
  - une stratégie de groupe ou un pare-feu, hors de l'application ;
  - une autre interface que WebView2.
- Dire quels lecteurs PDF et éditeurs tu utilises, si tu veux l'ouverture « à la bonne
  page ou ligne ».
- Le raccourci par défaut est `Alt+Shift+Space` (modifiable dans les réglages).

## Questions réglées
- OCR désactivé par défaut : gardé. Watcher : FFI `kernel32` à la main.
- Jalon 6 :
  - extraits par relecture du fichier ;
  - Tesseract non embarqué ;
  - lancement au démarrage en option, désactivé par défaut.

## Ensuite : jalon 7 (sur demande explicite)
- Benchmark sur plus de 20 000 fichiers : indexation, recherche par type de requête,
  latence des extraits (gros PDF), mémoire de l'application.
- Profilage avant toute optimisation.

## Pistes notées (jalon 7 ou plus tard)
- Jalon 3 : fautes dans le suffixe (`convolutoin`) ; recherche approchée ~25 ms sur
  297 000 termes ; top-k avec un tas, WAND.
- Jalon 4 : 70 pages scannées sur 337 dans un encodage non géré (CCITT/JBIG2 ?), à
  mesurer ; OCR des images incluses dans les DOCX/PPTX ; en-têtes et pieds de page DOCX ;
  images à l'envers (180°).
- Jalon 5 :
  - segments lus en entier en RAM (lecture par blocs ?) ;
  - clés sans accents « périmées » après suppression (voir `jalon5.md`, section 14) ;
  - première indexation ralentie par l'antivirus (lecture à froid) ;
  - chemins de plus de 260 caractères ;
  - `fusion_pendant_les_modifications` n'est qu'un test de fumée ;
  - mise à niveau d'un vrai index au format 1 jamais essayée.
- Jalon 6 :
  - extraits : extraire une seule page d'un PDF au lieu de tout le document ;
  - montrer la meilleure occurrence, pas la première ;
  - plusieurs dossiers indexés (changement du manifeste) ;
  - installeur NSIS jamais construit ;
  - redimensionnement d'une fenêtre sans bordure non vérifié.
