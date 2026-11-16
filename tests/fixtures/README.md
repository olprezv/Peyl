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
| `divers/photo.png` | fausse image (signature PNG, contenu bidon) : ignorée sans OCR, en échec avec OCR |

## `office/` : DOCX et PPTX (jalon 4)

| Fichier | Comment il a été produit | Ce qu'il teste |
|---|---|---|
| `td_series.pptx` | PowerPoint 365, par automatisation COM | 3 diapos ; « Plan » créée en 3e puis **déplacée en tête** (l'ordre d'affichage ne suit plus `slideN.xml`) ; notes de l'orateur sur la diapo 3 |
| `cours_integrales.docx` | **construit par un script Python** (`zipfile`), à la structure d'un fichier Word : Word, bloqué en automatisation, n'a pas pu l'enregistrer | paragraphe vide, tabulation, `w:proofErr`, signet, note de bas de page, tableau, lien hypertexte, entités XML, zone de texte en `mc:Choice` + `mc:Fallback`, texte supprimé et inséré en mode révision |

## `ocr/` : OCR (jalon 4)

| Fichier | Comment il a été produit | Ce qu'il teste |
|---|---|---|
| `tableau_rolle.png`, `tableau_rolle.jpg` | diapo PowerPoint exportée en image | « Le théorème de Rolle / dérivée nulle sur un intervalle » : accents, modèle français |
| `scan_rolle.pdf` | Chrome (`--print-to-pdf`) d'une page HTML qui ne contient que le JPEG | page « scannée » : aucun texte, une image `DCTDecode` |

## `ocr_envers/` : pages à l'envers (jalon 19)

| Fichier | Comment il a été produit | Ce qu'il teste |
|---|---|---|
| `tableau_rolle_envers.png` | Chrome (`--screenshot`) d'une page HTML qui montre `tableau_rolle.png` tourné de 180° (`transform: rotate(180deg)`) | image à l'envers : détectée par le modèle `osd`, retournée par GDI+, relue |
| `scan_rolle_envers.pdf` | Chrome (`--print-to-pdf`) d'une page qui ne contient que l'image précédente | page « scannée » à l'envers, image `FlateDecode` en `[/ICCBased]` à 3 composantes : retournée par IndexFiles |

Dans un dossier à part : les tests de `ocr/` comptent ses fichiers.

Les tests OCR lancent le vrai Tesseract ; sans Tesseract ou sans le modèle `fra`, ils
sont ignorés (avec un message) et la suite reste verte.

## `stem/` : listes de référence Snowball

`<langue>/voc.txt` (mots) et `<langue>/output.txt` (racines attendues), tirées
du dépôt officiel `snowballstem/snowball-data`.

Licences :
- `english/` : BSD à 3 clauses (voir `stem/COPYING`).
- `french/` : mélange de la liste Snowball d'origine (BSD à 3 clauses) et de mots
  extraits de Wikipédia en français, sous **CC BY-SA 3.0** (voir `stem/french/COPYING`).
  À garder en tête si le dépôt devient public.

## `ocr_rendu/` : page dont l'image n'est pas décodable par IndexFiles (jalon 20)

| Fichier | Comment il a été produit | Ce qu'il teste |
|---|---|---|
| `scan_ccitt.pdf` | `tableau_rolle.png` passé en noir et blanc puis en TIFF CCITT G4 (System.Drawing), lu par `tesseract … pdf` (Leptonica garde l'encodage G4), puis sa couche de texte invisible retirée avec lopdf (blocs `BT … ET`) | image `CCITTFaxDecode` : la page est rendue par le moteur PDF de Windows, puis lue par Tesseract |

Dans un dossier à part : les tests de `ocr/` comptent ses fichiers.
