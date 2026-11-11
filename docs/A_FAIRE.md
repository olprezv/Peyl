# À faire à la reprise (état au 2026-11-11)

Jalon 2 terminé et commité. Les 92 tests passent. L'explication est dans `docs/jalon2.md`.

## Petits restes du jalon 2 (non critiques)
1. **Message d'avertissement** dans `crates/cli/src/main.rs` (`run_index`) : le `\` de
   continuation laisse une longue suite d'espaces au milieu du texte. Mettre le texte sur
   une seule ligne.
2. **Mettre à jour `docs/jalon2.md`** :
   - recherche en un seul passage par terme : 5 000 résultats en ~1 ms au lieu de ~1 s ;
   - le ménage ne touche que les fichiers créés par l'index (`seg_<chiffres>.ixf`,
     `.ixf.tmp`, `MANIFEST.tmp`) ;
   - avertissement quand on réindexe un autre dossier dans le même `--index-dir` ;
   - requêtes qui commencent par un tiret acceptées (`search "-brouillon"`) ;
   - limite à ajouter : la première indexation de fichiers jamais ouverts est ralentie
     par l'antivirus Windows (5 000 petits fichiers : 106 s la première fois, 1 s
     ensuite) ;
   - limite à ajouter : un seul dossier indexé par `--index-dir`.
3. **Vérifier deux affirmations de `jalon2.md` (sections 5.1 et 5.2)**, écrites de mémoire :
   - ce que `std::fs::rename` appelle vraiment sous Windows avec Rust 1.99 (lire le
     source de std, composant `rust-src`). Si ce n'est pas confirmé, décrire le
     comportement sans nommer l'API ;
   - remplacer « Windows ne permet pas de forcer le renommage sur le disque » par la
     formulation exacte : le code ne demande pas de renommage écrit immédiatement
     (`MOVEFILE_WRITE_THROUGH`).
4. **Relancer la suite de tests dans un clone neuf**, comme au jalon 1.
5. **Préciser dans les docs** que `recherche_pendant_une_reindexation` dépend du timing
   et d'une fenêtre de nouvel essai d'environ 1 s.

## Ensuite : jalon 3
- **BM25** : les tf sont dans la partie « documents » des postings, la longueur des
  documents dans `DocMeta.token_count`.
- **Phrase exacte** : décoder les positions, puis vérifier les écarts (les mots vides
  consomment une position).
- **Tolérance aux fautes** : automate de Levenshtein sur le vocabulaire trié
  (`Table::for_each`).
- **Trier les résultats par score** au lieu de les trier par chemin.
