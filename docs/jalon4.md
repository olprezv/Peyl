# Jalon 4 : ce qui se passe, expliqué

Le jalon 4 apprend à IndexFiles à lire trois nouvelles sortes de fichiers :

1. **DOCX** (Word) : localisé au **paragraphe** ;
2. **PPTX** (PowerPoint) : localisé à la **diapositive**, notes de l'orateur comprises ;
3. **images et PDF scannés**, par **OCR** avec Tesseract (désactivé par défaut, activé par
   `--ocr`).

Tes trois choix :
- **ZIP et XML écrits de zéro**, donc aucune nouvelle crate. `flate2`, qui fait la
  décompression, était déjà dans le projet via `lopdf` ; il devient seulement une
  dépendance directe, à la même version.
- **Tesseract installé sur D:**, dans `D:\Programs\Tesseract-OCR`.
- **PDF scannés lus par leurs images intégrées**, sans pdfium.

Le format d'index passe en **version 2** (deux nouvelles unités de localisation). Un
index du jalon 3 est refusé avec un message clair : il faut relancer
`indexfiles index` une fois.

---

## 1. En bref

```powershell
PS> indexfiles index C:\Users\moi\Documents
...
23 image(s) ignorée(s) : OCR désactivé (ajoute --ocr pour les lire)
337 page(s) de PDF sans texte, probablement scannée(s) : ajoute --ocr pour les lire

PS> indexfiles search alembert
office\td_series.pptx  (diapo 3)

PS> indexfiles search bertrand
office\cours_integrales.docx  (paragraphe 11)

PS> indexfiles index C:\Users\moi\Documents --ocr
OCR : D:\Programs\Tesseract-OCR\tesseract.exe (fra+eng)
...
OCR                 : 3 reconnue(s), 0 depuis le cache, 0 échec(s), 0 page(s) scannée(s) non prise(s) en charge

PS> indexfiles search '\"théorème de Rolle\"'
ocr\scan_rolle.pdf  (page 1)
ocr\tableau_rolle.jpg  (ligne 1)
ocr\tableau_rolle.png  (ligne 1)
```

| Format | Unité | Exemple |
|---|---|---|
| DOCX, DOCM | paragraphe non vide | `paragraphe 11` |
| PPTX, PPTM | diapositive (dans l'ordre d'affichage) | `diapo 3` |
| PNG, JPEG, TIFF, BMP, WebP, GIF (avec `--ocr`) | ligne du texte reconnu | `ligne 1` |
| PDF scanné (avec `--ocr`) | page | `page 1` |

Les anciens `.doc` et `.ppt` (formats binaires d'avant 2007) ne sont pas lus.

---

## 2. Le trajet d'un fichier

```text
                       ┌─ .txt .md .rs …  → text.rs   (encodages)            → lignes
                       ├─ .pdf            → pdf.rs    (lopdf)                → pages
fichier ─► file_kind ──┤                        └─ page vide + image ─► ocr.rs
                       ├─ .docx           → zip.rs → xml.rs → office.rs      → paragraphes
                       ├─ .pptx           → zip.rs → xml.rs → office.rs      → diapositives
                       └─ .png .jpg …     → ocr.rs (tesseract.exe)           → lignes
```

Chaque extracteur rend la même structure qu'aux jalons précédents : un seul `String` et
la liste des débuts d'unité (`Extracted`). L'index, les requêtes et le classement n'ont
**pas changé d'une ligne** : ils ne savent pas d'où vient le texte. C'est le bénéfice du
découpage du jalon 1.

---

## 3. Le lecteur ZIP (`extract/zip.rs`)

Un DOCX ou un PPTX est une archive ZIP : renomme `cours.docx` en `cours.zip` et
ouvre-le, tu verras des dossiers de fichiers XML.

### Le format, lu à rebours

```text
┌ en-tête local 1 ┐┌ données 1 ┐ … ┌ répertoire central ┐┌ fin (EOCD) ┐
  PK\3\4 + nom        compressées     PK\1\2 par fichier    PK\5\6
```

1. **La fin d'archive** (EOCD, *end of central directory*) occupe 22 octets, suivis
   d'un commentaire d'au plus 65 535 octets. On la cherche donc à rebours dans cette
   zone : signature `PK\5\6`, et la longueur du commentaire doit mener exactement à la
   fin du fichier.
2. Elle donne la position du **répertoire central** : une entrée de 46 octets (plus le
   nom) par fichier, avec sa méthode de compression, ses tailles, son CRC-32 et la
   position de son en-tête local.
3. Les **données** commencent juste après l'en-tête local (30 octets, plus le nom et un
   champ « extra »).

Pourquoi à rebours, et pas du début ? Parce que le répertoire central fait foi : un
fichier peut avoir été remplacé dans l'archive, auquel cas l'ancien en-tête local reste
présent mais n'est plus référencé.

### Les structures

```rust
pub struct Entry {
    pub name: String,
    method: u16,         // 0 : stocké tel quel, 8 : deflate (les seules acceptées)
    flags: u16,          // bit 0 : chiffré → refusé
    crc: u32,            // CRC-32 du contenu décompressé
    compressed: u64,
    size: u64,           // taille annoncée : sert à VÉRIFIER, jamais à allouer
    local_offset: u64,
}

pub struct Archive<'a> {
    bytes: &'a [u8],     // le fichier entier, emprunté : rien n'est copié
    entries: Vec<Entry>,
}
```

### Les garde-fous

| Attaque ou accident | Parade |
|---|---|
| **Bombe ZIP** : 50 Ko compressés qui donnent 50 Mo, ou 50 Go | la taille annoncée n'est jamais crue. La décompression lit au plus `limite + 1` octets (`Read::take`) : un octet de trop suffit à savoir que c'est trop, sans jamais décompresser au-delà. Limite : 64 Mo par fichier XML, 256 Mo par document. |
| Position ou longueur trafiquée | chaque accès passe par `get(..)`, qui renvoie `None` hors limites ; tous les calculs de position sont vérifiés (`checked_add`) |
| Contenu abîmé | CRC-32 recalculé et comparé (le même code que pour l'index du jalon 2 : ZIP utilise le même polynôme) |
| Nombre d'entrées absurde | l'allocation est bornée par la taille réelle du répertoire (46 octets par entrée au moins) |
| Chiffrement, ZIP64 (plus de 4 Go) | refusés avec un message |

Le test `bombe_zip_arretee_a_la_limite` compresse 50 Mo de zéros en moins de 100 Ko, et
vérifie qu'ils sont refusés à 1 Mo. `archive_abimee_ne_panique_jamais` tronque une
archive à **chaque** longueur et modifie **chaque** octet (3 façons) : jamais de panique.

---

## 4. Le lecteur XML (`extract/xml.rs`)

### Un lecteur « à la demande »

Il ne construit pas d'arbre en mémoire. Il découpe le texte en **événements**, l'un
après l'autre :

```rust
pub enum Event<'a> {
    Start { name: &'a str, attrs: &'a str, empty: bool },   // <w:p a="1">, <w:br/>
    End { name: &'a str },                                  // </w:p>
    Text(Cow<'a, str>),                                     // Bonjour
}
```

```text
<w:p><w:t>Bonjour</w:t><w:br/></w:p>
  → Start w:p · Start w:t · Text "Bonjour" · End w:t · Start w:br (vide) · End w:p
```

Un `document.xml` de 20 Mo ne coûte que le texte extrait, pas un arbre de 20 Mo
d'objets. Les noms et attributs **empruntent** le texte d'origine (`&'a str`). Le texte
n'est copié (`Cow::Owned`) que s'il contient une entité à décoder (`&amp;`…).

### Ce qu'il ne fait volontairement pas : les DTD

Une déclaration `<!DOCTYPE …>`, avec ses éventuelles définitions d'entités, est
**sautée sans être lue**. Deux attaques classiques sont ainsi impossibles par
construction, et non par réglage :

- **XXE** (*XML external entity*) : `<!ENTITY x SYSTEM "file:///C:/secret.txt">`
  suivi de `&x;` recopierait un fichier local dans le texte indexé ;
- **« milliard de rires »** : dix entités imbriquées qui se multiplient par 10 à
  chaque niveau donnent un milliard de copies, et épuisent la mémoire.

Seules les 5 entités prédéfinies (`&amp;` `&lt;` `&gt;` `&quot;` `&apos;`) et les
références numériques (`&#233;`, `&#xE9;`) sont décodées ; une entité inconnue reste
telle quelle. Le test `dtd_ignoree_xxe_impossible` contient les deux attaques.

Les fichiers Office n'ont jamais de DTD : on ne perd rien.

---

## 5. DOCX et PPTX (`extract/office.rs`)

### DOCX : une unité par paragraphe non vide

```text
cours.docx
├── word/document.xml    le corps : <w:body><w:p><w:r><w:t>texte</w:t></w:r></w:p>…
├── word/footnotes.xml   notes de bas de page
└── word/endnotes.xml    notes de fin
```

**Pourquoi des paragraphes et pas des pages ?** Un DOCX ne contient pas de pages. Le
découpage en pages est calculé par Word à l'affichage, et il change avec la police,
l'imprimante ou la version de Word. Le paragraphe est la seule unité stable. Les
paragraphes **vides** ne sont pas comptés, pour que « paragraphe 11 » corresponde à ce
que tu vois.

Ce qui est lu, et ce qui ne l'est pas :

| Élément | Traitement |
|---|---|
| `<w:t>` | le texte |
| `<w:tab/>`, `<w:br/>` | tabulation, saut de ligne |
| `<w:p>` (y compris dans un tableau ou une zone de texte) | début et fin d'unité |
| `<w:delText>` (texte supprimé en mode révision) | ignoré : il n'est plus dans le document |
| `<w:instrText>` (codes de champ) | ignoré |
| `<mc:Fallback>` | **ignoré** (voir plus bas) |
| notes de bas de page et de fin | ajoutées après le corps |
| en-têtes, pieds de page, commentaires | non lus (répétitifs, ou hors du texte) |

### PPTX : une unité par diapositive, dans l'ordre d'affichage

```text
cours.pptx
├── ppt/presentation.xml                <p:sldIdLst> : l'ORDRE des diapos
├── ppt/_rels/presentation.xml.rels     rId → fichier
├── ppt/slides/slide1.xml               le texte : <a:t>
├── ppt/slides/_rels/slide1.xml.rels    → ses notes
└── ppt/notesSlides/notesSlide1.xml     notes de l'orateur
```

**Piège** : l'ordre d'affichage n'est pas celui des noms de fichiers. Une diapo créée
en 3ᵉ puis déplacée en tête garde son fichier `slide3.xml`. L'ordre vrai est la liste
`<p:sldId r:id="rId7"/>` de `presentation.xml`, et chaque `rId` est traduit en nom de
fichier par le fichier de **relations** (`.rels`). La fixture `td_series.pptx` a été
construite exactement ainsi, et le test vérifie que « Plan » est bien la diapo 1. Si
`presentation.xml` manque, on se replie sur l'ordre des numéros (`slide2` avant
`slide10` : comparaison numérique, pas alphabétique).

Les **notes de l'orateur** sont ajoutées à la diapo, pour qu'une recherche dans les
notes renvoie à la bonne diapo. Les champs `<a:fld>` (numéro de diapo, date) sont
ignorés, car ils n'apporteraient que du bruit.

### Le texte en double : `mc:Fallback`

Un objet récent (zone de texte, SmartArt, forme) est écrit **deux fois** :

```xml
<mc:AlternateContent>
  <mc:Choice Requires="wps">  …version moderne… <w:t>lemme de Cantor</w:t> </mc:Choice>
  <mc:Fallback>               …version pour Word 2007… <w:t>lemme de Cantor</w:t> </mc:Fallback>
</mc:AlternateContent>
```

Sans précaution, chaque mot d'une zone de texte compterait double, ce qui fausserait
BM25 (tf doublé). On ignore tout ce qui est dans `<mc:Fallback>`, en comptant la
profondeur d'imbrication. Le test `docx_zone_de_texte_comptee_une_fois` le vérifie.

### Le chemin des relations

Une cible de relation est relative au dossier de la partie qui la cite :
`ppt/slides/` + `../notesSlides/notesSlide1.xml` = `ppt/notesSlides/notesSlide1.xml`.
La fonction `resolve` traite `..` et `.`, et ne sort jamais de l'archive : un `..` de
trop est simplement ignoré. Ce n'est de toute façon qu'un nom cherché **dans**
l'archive, jamais un chemin du disque.

---

## 6. L'OCR (`extract/ocr.rs`)

### Pourquoi `tesseract.exe` en sous-processus

| | Sous-processus (choisi) | Bibliothèque liée |
|---|---|---|
| Plantage sur une image piégée | ne touche que Tesseract | fait tomber tout l'indexeur |
| Blocage | délai maximal de 120 s, puis arrêt | bloque l'indexation |
| Charge machine | priorité « inférieure à la normale », un seul thread (`OMP_THREAD_LIMIT=1`) | à régler dans le code C++ |
| Compilation sous Windows | aucune | Leptonica + Tesseract en C++, vcpkg… |
| Coût | ~50 ms de lancement par image | aucun |

Le lancement coûte peu devant l'OCR lui-même (environ 300 ms pour une diapo). Sous
Windows, deux options de création de processus évitent qu'une fenêtre de console
clignote à chaque image et baissent la priorité : `CREATE_NO_WINDOW` et
`BELOW_NORMAL_PRIORITY_CLASS`, via `std::os::windows::process::CommandExt`, sans
dépendance.

**Où est Tesseract ?** Dans cet ordre : `--tesseract <exe>`, la variable
`INDEXFILES_TESSERACT`, le `PATH`, puis `D:\Programs\Tesseract-OCR` et
`C:\Program Files\Tesseract-OCR`. Les langues : `fra+eng`, ou la partie installée.

**Détail Windows** : l'image est recopiée sous un nom ASCII (`img12.png`) dans un dossier
temporaire avant d'être passée à Tesseract. Sous Windows, ses bibliothèques d'images ne
lisent pas toujours un chemin avec des accents. Chaque instance d'`Ocr` a son propre
dossier temporaire, supprimé à la fin.

### Pourquoi désactivé par défaut

C'est **mon** choix, pas le tien : à toi de dire s'il te convient. Un fichier texte
s'indexe en quelques millisecondes, une image en une à plusieurs secondes. Un dossier
de photos de vacances (des milliers de JPEG sans texte) coûterait des heures à la
première indexation, pour rien. L'OCR est donc opt-in (`--ocr`), et la CLI dit
**combien** d'images et de pages scannées elle a laissées de côté. Tu n'es donc jamais
dans le flou.

### Le cache

Tant que chaque indexation recommence tout (jusqu'au jalon 5), refaire l'OCR à chaque
fois serait rédhibitoire. Le texte reconnu est gardé dans
`<dossier d'index>\ocr-cache\`, un fichier par image ou par page scannée.

```text
ocr-cache\8b85dd70f3ca0567.txt
┌──────────────────────────────────────────────────────────────────────────┐
│ D:\…\tableau_rolle.jpg|34961|1794495127474833500|fra+eng   ← clé complète │
│ Le théorème de Rolle                                       ← texte        │
│ dérivée nulle sur un intervalle                                           │
└──────────────────────────────────────────────────────────────────────────┘
```

- **La clé** : chemin, taille, date de modification, numéro de page (PDF), langues. Si
  le fichier change, sa taille ou sa date change, donc la clé aussi, et l'OCR est
  refait.
- **Le nom du fichier** est une empreinte FNV-1a 64 bits de la clé (16 chiffres
  hexadécimaux). La clé complète est recopiée en première ligne et **vérifiée à la
  lecture** : deux clés qui auraient la même empreinte ne se confondent jamais.
- **Écriture atomique** : fichier temporaire puis renommage, comme pour l'index au
  jalon 2. Une coupure de courant ne laisse jamais une entrée à moitié écrite.

Sur les fixtures, la deuxième indexation fait **0 OCR et 3 lectures du cache** (test
`ocr_images_et_pdf_scanne_puis_cache`).

### Les modèles installés

`D:\Programs\Tesseract-OCR\tessdata\` :
- `eng.traineddata` (3,9 Mo), fourni par l'installeur UB-Mannheim. Sa taille correspond
  à la famille **rapide** (`tessdata_fast`) ;
- `fra.traineddata` (13,6 Mo), que j'ai téléchargé depuis le dépôt officiel
  `tesseract-ocr/tessdata`, la famille **standard**, plus précise et un peu plus lente ;
- `osd.traineddata` : détection de l'orientation et de l'écriture.

Ce ne sont donc pas les mêmes familles : je l'avais affirmé à tort.

---

## 7. Les PDF scannés (`extract/pdf.rs`)

Une page scannée n'a pas de texte, seulement une image. On ne « dessine » pas la page,
ce qui demanderait pdfium : on récupère **l'image intégrée la plus grande** de la page,
ce qui suffit pour un scan, où la page entière est une image.

**Quand une page est-elle « scannée » ?** Quand son texte extrait contient moins de
16 caractères alphanumériques. Un numéro de page seul ne suffit pas à dire qu'elle a du
texte.

| Encodage de l'image (`/Filter`) | Traitement |
|---|---|
| `DCTDecode` | c'est un JPEG : passé tel quel |
| `JPXDecode` | c'est un JPEG 2000 : passé tel quel |
| `FlateDecode` ou aucun, 8 bits gris ou RVB, ou 1 bit gris | décompressé (borné), puis écrit en PNM |
| `CCITTFaxDecode`, `JBIG2Decode`, prédicteurs PNG, autres espaces de couleur | page comptée « non prise en charge » |

**Le PNM** est le format d'image le plus simple qui soit : un en-tête texte, puis les
pixels bruts. On l'écrit en trois lignes de code, et Tesseract le lit.

```text
P5            gris 8 bits (P6 : couleur, P4 : noir et blanc 1 bit)
1240 1754     largeur hauteur
255           valeur maximale
…pixels…
```

Un piège : en 1 bit, le PDF code le noir par 0, et le PBM par 1. On inverse donc les
bits (test `image_1_bit_inversee_en_pbm`).

La décompression est bornée par la taille attendue (`largeur × hauteur × octets par
pixel`). Une image qui annonce 10×10 pixels, mais dont le flux se décompresse en 50 Mo,
s'arrête à 100 octets (test `jpeg_passe_tel_quel_et_encodages_refuses`).

**Sans `--ocr`**, les pages qui semblent scannées (sans texte, mais avec une image) sont
comptées et la CLI le signale : `337 page(s) de PDF sans texte, probablement
scannée(s)`.

---

## 8. Format d'index : version 2

Seul changement : l'octet « unité » de chaque document peut valoir 2 (paragraphe) ou
3 (diapositive). `VERSION` passe de 1 à 2, et `docs/jalon2.md` est à jour. Un index
au format 1 donne :

```text
erreur : index créé par une version précédente (format 1, attendu 2) : relance « indexfiles index <dossier> »
```

**Ton index réel** (`%LOCALAPPDATA%\IndexFiles\index`) est au format 1 : relance
`indexfiles index` une fois.

---

## 9. Essais sur tes vrais fichiers

J'ai indexé `Documents` et `Téléchargements`, en lecture seule, vers un index
temporaire. Je ne cite aucun nom de fichier, seulement des comptes.

**Sans OCR** (build release) :

| Dossier | Documents indexés | Temps | Échecs | Images ignorées | Pages scannées signalées |
|---|---|---|---|---|---|
| Documents | 1 042 | 58 s | 0 | 23 | 337 |
| Téléchargements | 450 | 39 s | 11 (tous « contenu binaire ») | 22 | 161 |

Les 11 échecs sont des fichiers binaires portant une extension de texte (`.txt`,
`.json`…), notés puis ignorés comme prévu.

| Format | Fichiers | Sans texte | Tokens en moyenne | Unités en moyenne |
|---|---|---|---|---|
| DOCX | 14 + 33 = **47** | **0** | 692 / 5 139 | 19 / 130 paragraphes |
| PPTX | 2 + 13 = **15** | **0** | 900 / 1 520 | 11 / 26 diapos |
| PDF | 61 + 254 | 5 + 15 | 946 / 2 678 | 33 / 16 pages |

Les 47 DOCX et 15 PPTX enregistrés par le vrai Word et le vrai PowerPoint sont tous lus,
sans erreur. C'est la vérification qui compte, puisque la fixture DOCX a été construite
par un script (section 10).

**Avec OCR**, sur `Documents` :

| Mesure | Résultat |
|---|---|
| Images et pages lues par Tesseract | **289** (22 images + 267 pages scannées) |
| Temps d'indexation | 170 s, contre 58 s sans OCR : **~0,4 s par image ou page** |
| Pages scannées non prises en charge | **70** sur 337 (encodage d'image non géré) |
| Échecs | 1 : une image BMP que Tesseract ne sait pas lire, notée puis ignorée |
| Texte reconnu | ~11 700 mots, désormais cherchables |
| **Deuxième indexation** (cache) | **22 s**, 0 OCR, 289 lectures du cache |

Sur les 70 pages non prises en charge : une recherche brute dans les fichiers ne trouve
`CCITTFaxDecode` ou `JBIG2Decode` que dans un seul PDF. Ces noms peuvent aussi être
cachés dans des flux compressés, donc je ne peux pas dire précisément quels encodages
sont en cause. Ce sera à mesurer si tu veux gagner ces pages (section 12).

Les 22 s de la deuxième indexation sont plus rapides que les 58 s de la première
indexation sans OCR : l'antivirus avait déjà analysé les fichiers (voir `jalon2.md`).

---

## 10. Les fixtures, et comment elles ont été faites

| Fichier | Produit par |
|---|---|
| `office/td_series.pptx` | PowerPoint 365 (automatisation COM) ; la diapo « Plan » est déplacée en tête |
| `office/cours_integrales.docx` | **un script Python** (`zipfile`), à la structure d'un fichier Word |
| `ocr/tableau_rolle.png`, `.jpg` | une diapo PowerPoint exportée en image |
| `ocr/scan_rolle.pdf` | Chrome (`--print-to-pdf`) d'une page HTML qui ne contient que le JPEG |

**Honnêtement** : je voulais générer le DOCX avec Word, mais Word s'est bloqué en
automatisation (probablement sur une boîte de dialogue invisible). Le DOCX de test est
donc **synthétique** : il reproduit fidèlement la structure de Word (`w:proofErr`,
signets, `mc:AlternateContent`, révisions, note de bas de page), mais il vérifie mon
modèle de ce qu'écrit Word, pas Word lui-même. Les 47 vrais DOCX de la section 9
comblent ce manque.

Autre leçon : mon premier script PowerShell était en UTF-8 **sans BOM**, et Windows
PowerShell 5.1 l'a lu en Windows-1252. Les accents tapés dans PowerPoint étaient donc
corrompus (`sÃ©ries`), et l'OCR les relisait fidèlement… corrompus. Le script a été
réenregistré avec BOM et les fixtures régénérées. Le test OCR vérifie maintenant des
accents (`"théorème de Rolle"`), et attraperait ce genre d'erreur.

---

## 11. Les tests ajoutés (147 au total, tous verts)

| Test | Ce qu'il vérifie |
|---|---|
| `zip::lit_stocke_et_deflate`, `crc_et_tailles_verifies`, `pas_un_zip` | les deux méthodes, CRC-32 |
| `zip::bombe_zip_arretee_a_la_limite` | 50 Mo de zéros refusés à 1 Mo |
| `zip::archive_abimee_ne_panique_jamais` | toutes les troncatures, chaque octet modifié 3 fois |
| `xml::balises_texte_et_attributs`, `attributs`, `entites`, `commentaires_cdata_doctype` | le lecteur XML |
| `xml::dtd_ignoree_xxe_impossible` | XXE et « milliard de rires » sans effet |
| `xml::xml_mal_forme_ne_panique_jamais` | 15 débuts de document tronqués ou absurdes |
| `office::docx_*`, `pptx_*`, `chemins_relatifs`, `bombe_dans_un_docx` | paragraphes, `mc:Fallback`, révisions, notes, ordre des diapos, repli numérique, `a:fld` |
| `pdf::image_grise_flate_devient_un_pgm`, `image_1_bit_inversee_en_pbm`, `jpeg_passe_tel_quel_et_encodages_refuses` | conversion des images de PDF, bombe dans une image |
| `ocr::empreinte_connue`, `cle_de_cache`, `introuvable_si_chemin_explicite_absent` | FNV-1a, clé de cache |
| `docx_paragraphes_notes_et_pieges`, `docx_zone_de_texte_comptee_une_fois`, `pptx_ordre_d_affichage_et_notes` | sur les fixtures |
| `images_ignorees_sans_ocr` | images comptées, page scannée signalée |
| `ocr_images_et_pdf_scanne_puis_cache` | **vrai Tesseract** : accents, PNG, JPEG, PDF scanné, puis 100 % cache |
| `ocr_image_illisible_notee_sans_plantage` | une fausse image donne une erreur notée |
| `office_abime_ne_panique_jamais` | chaque octet du vrai DOCX, un octet sur 29 du vrai PPTX, et des troncatures |

Les tests OCR sont **ignorés** (avec un message), et non en échec, si Tesseract ou son
modèle `fra` manque : un clone sur une autre machine reste vert.

---

## 12. Limites connues

- **Scans CCITT et JBIG2** (fréquents sur les vieux scanners de bureau, en noir et blanc)
  : non pris en charge. La page est comptée « non prise en charge » dans le bilan.
- **Une seule image par page** : si un scan est découpé en bandes (plusieurs images sur
  une page), seule la plus grande est lue.
- **Images dans un « form XObject »** (une image imbriquée dans un sous-dessin) : non
  vues, et pas comptées.
- **Images à l'intérieur des DOCX et PPTX** (captures d'écran collées dans une diapo) :
  pas d'OCR.
- **En-têtes et pieds de page des DOCX** : non lus.
- **Orientation** : une image tournée de 90° est bien lue (essayé), une image à l'envers
  (180°) donne du charabia. `--psm 1`, qui utilise le modèle `osd`, n'a pas fait mieux
  sur cet essai.
- **Le cache OCR n'est jamais purgé** : une entrée pour un fichier supprimé reste. Les
  échecs et les délais dépassés ne sont pas mis en cache, ils sont retentés à chaque
  indexation.
- **Formats binaires anciens** `.doc` et `.ppt` : non lus.

## 13. Suite : jalon 5

**Watcher incrémental, résistance aux crashs, recherche pendant l'indexation.**
- Surveiller les dossiers (`ReadDirectoryChangesW` sous Windows) et réindexer seulement
  les fichiers modifiés. La taille et la date sont enregistrées depuis le jalon 2.
- Plusieurs segments par manifeste, des marques de suppression (*tombstones*), et une
  fusion des segments en tâche de fond.
- Un instantané partagé (`Arc`) pour chercher sans verrou pendant que l'indexeur écrit.
- C'est aussi là que le cache OCR deviendra moins crucial, puisqu'un fichier inchangé ne
  sera plus relu, et qu'on pourra le purger.
- Pour ton futur explorateur de fichiers, c'est le jalon qui compte le plus : un index
  toujours à jour.
