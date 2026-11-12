# À faire à la reprise (état au 2026-11-12)

Jalon 2 terminé et commité. Les 92 tests passent. L'explication est dans `docs/jalon2.md`.

## Restes du jalon 2 : faits (2026-11-12)
Avertissement sur une ligne, `docs/jalon2.md` complété, appels de `std::fs::rename`
vérifiés dans le source de `std`, suite de tests verte dans un clone neuf (92 tests).

## Ensuite : jalon 3
- **BM25** : les tf sont dans la partie « documents » des postings, la longueur des
  documents dans `DocMeta.token_count`.
- **Phrase exacte** : décoder les positions, puis vérifier les écarts (les mots vides
  consomment une position).
- **Tolérance aux fautes** : automate de Levenshtein sur le vocabulaire trié
  (`Table::for_each`).
- **Trier les résultats par score** au lieu de les trier par chemin.
