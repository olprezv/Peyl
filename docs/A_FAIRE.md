# À faire à la reprise (état au 2026-11-12)

Jalon 5 **terminé et commité**. Les 180 tests passent. L'explication est dans
`docs/jalon5.md`. Rien n'est en cours.

## À faire par l'auteur
- **Lancer `indexfiles index <dossier>` une fois** sur tes vrais fichiers.
  `%LOCALAPPDATA%\IndexFiles` n'existe plus sur ce laptop (constaté le 12/11) : ce sera
  une première indexation ordinaire. Un ancien index (format 1) serait de toute façon
  reconstruit tout seul, et une interruption reprendrait où elle en était. Ensuite,
  seuls les changements sont relus, ou `indexfiles watch <dossier>` tient l'index à jour.
- Passer la **même option `--ocr`** à `index` et à `watch` : sinon, reconstruction
  complète.

## Questions réglées
- OCR désactivé par défaut (`--ocr` pour l'activer) : **gardé** (réponse de l'auteur).
- Watcher : FFI `kernel32` écrite à la main, `unsafe` confiné dans `watch/win32.rs`
  (réponse de l'auteur).

## Ensuite : jalon 6 (sur demande explicite)
- Interface Tauri 2 + Vue 3, fenêtre type Spotlight, raccourci global.
- Le cœur appelé directement : `Arc<Index>` + `watch::run` dans un thread, recherche
  dans `snapshot()` à chaque frappe.
- À trancher alors : extraits surlignés (relire le passage dans le fichier), packaging de
  Tesseract, lancement au démarrage de Windows.

## Pistes notées (jalon 7 ou plus tard)
- Jalon 3 : fautes dans le suffixe (`convolutoin`) ; recherche approchée ~25 ms sur
  297 000 termes ; top-k avec un tas, WAND.
- Jalon 4 : 70 pages scannées sur 337 dans un encodage non géré (CCITT/JBIG2 ?), à
  mesurer ; OCR des images incluses dans les DOCX/PPTX ; en-têtes et pieds de page DOCX ;
  images à l'envers (180°).
- Jalon 5 : segments lus en entier en RAM (lecture par blocs ?) ; clés sans accents
  « périmées » après suppression (voir `jalon5.md`, section 14) ; première indexation
  ralentie par l'antivirus (lecture à froid) ; chemins de plus de 260 caractères ;
  `fusion_pendant_les_modifications` n'est qu'un test de fumée (un test déterministe
  d'une suppression pendant une fusion serait mieux) ; mise à niveau d'un vrai index au
  format 1 jamais essayée (seulement un segment ramené au format 1 à la main).
