# À faire à la reprise (état au 2026-11-12)

Jalon 4 terminé et commité. Les 147 tests passent. L'explication est dans
`docs/jalon4.md`.

## À faire par l'auteur
- **Réindexer une fois** : l'index réel est au format 1, le programme attend le format 2.
- **Word bloqué** : un `WINWORD.EXE` invisible, lancé par l'automatisation pendant la
  création des fixtures, tourne peut-être encore (Gestionnaire des tâches). Il ne contient
  aucun document à garder.

## Questions en attente d'une réponse de l'auteur
- **OCR désactivé par défaut** (`--ocr` pour l'activer) : choix de Claude, pas encore
  validé. Le garder, ou l'activer par défaut ?

## Ensuite : jalon 5 (sur demande explicite)
- Watcher (`ReadDirectoryChangesW`), réindexation des seuls fichiers modifiés (taille +
  date déjà enregistrées).
- Plusieurs segments par manifeste, marques de suppression, fusion en tâche de fond.
- Instantané partagé (`Arc`) pour chercher sans verrou pendant l'écriture.
- Purge du cache OCR (entrées des fichiers supprimés).

## Pistes notées (jalon 7 ou plus tard)
- Jalon 3 : fautes dans le suffixe (`convolutoin`) ; recherche approchée ~25 ms sur
  297 000 termes ; top-k avec un tas, WAND.
- Jalon 4 : 70 pages scannées sur 337 dans un encodage non géré (CCITT/JBIG2 ?), à
  mesurer ; OCR des images incluses dans les DOCX/PPTX ; en-têtes et pieds de page DOCX ;
  images à l'envers (180°).
