# À faire à la reprise (état au 2026-11-12)

Jalon 3 terminé et commité. Les 110 tests passent. L'explication est dans
`docs/jalon3.md`.

## Ensuite : jalon 4 (sur demande explicite)
- **DOCX, PPTX** : archives ZIP + XML. Crates de lecture à faire valider avant de les
  ajouter (ZIP avec limite de taille décompressée, XML sans entités externes). Une
  diapositive = une unité de localisation (`UnitKind::Slide`) : changement de `VERSION`
  et mise à jour de `docs/jalon2.md`.
- **OCR** : trancher entre `tesseract.exe` en sous-processus (préférence), l'OCR de
  Windows, ou Tesseract lié en C. PDF scannés : rendu des pages (pdfium).

## Pistes notées au jalon 3 (pour le jalon 7)
- Fautes dans le suffixe non retrouvées (`convolutoin`, `convergance`) : un vocabulaire de
  mots entiers en plus ? Mesurer le surcoût.
- Recherche approchée : ~25 ms sur 297 000 termes (une allocation par ligne de
  l'automate, décodage complet du vocabulaire).
- Top-k avec un tas, et WAND, au lieu de classer tous les résultats.
