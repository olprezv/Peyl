# Jeu de fichiers de test

Ces fichiers sont versionnés **octet pour octet** (`-text` dans `.gitattributes`) :
ne pas les ouvrir puis les réenregistrer avec un éditeur qui changerait l'encodage.

## `corpus/` : tests d'intégration de la recherche

| Fichier | Ce qu'il teste |
|---|---|
| `cours/signal.pdf` | PDF réel de 3 pages (imprimé par Chrome) : « convolution » en page 2, « Nyquist » en page 3 |
| `notes/revisions_bom_crlf.txt` | UTF-8 avec BOM, fins de ligne CRLF, ligne vide |
| `notes/ancien_windows1252.txt` | encodage Windows-1252 (repli si l'UTF-8 est invalide) |
| `notes/fourier_utf16.txt` | UTF-16 LE avec BOM |
| `notes/algorithmes.md` | Markdown traité comme texte brut |
| `notes/vide.txt` | fichier vide |
| `code/moyenne.py` | identifiants de code (`calculer_moyenne`) |
| `english/lecture.md` | document anglais (racinisation anglaise) |
| `node_modules/…` | doit être exclu par défaut |
| `divers/binaire.txt`, `divers/corrompu.pdf` | illisibles : notés et ignorés, sans plantage |
| `divers/photo.png` | format non pris en charge : ignoré |

## `stem/` : listes de référence Snowball

`<langue>/voc.txt` (mots) et `<langue>/output.txt` (racines attendues), tirées
du dépôt officiel `snowballstem/snowball-data`.

Licences :
- `english/` : BSD à 3 clauses (voir `stem/COPYING`).
- `french/` : mélange de la liste Snowball d'origine (BSD à 3 clauses) et de mots
  extraits de Wikipédia en français, sous **CC BY-SA 3.0** (voir `stem/french/COPYING`).
  À garder en tête si le dépôt devient public.
