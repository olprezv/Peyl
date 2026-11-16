# Jalon 19 : extraction plus complète, fautes dans le suffixe, aperçu Office plus fidèle

Ce jalon reprend les **pistes notées** des jalons 3 et 4 (`docs/A_FAIRE.md`) : ce que
l'extraction laissait de côté (en-têtes des DOCX, texte des images, pages scannées à
l'envers, images de PDF en couleurs étalonnées), les fautes de frappe dans la fin d'un
mot, et la question de WAND. Il améliore aussi l'aperçu Office du jalon 16 : formats de
nombres et de dates d'Excel, diapositives dessinées avec chaque forme à sa place.

Branche `jalon19`, fusionnée dans `main`. Rien dans l'interface hors de l'aperçu Office.

| Partie | Fichiers | Section |
|---|---|---|
| `MANIFEST` v4 : version de l'extraction | `store/manifest.rs`, `store/writer.rs`, `extract/mod.rs` | 1 |
| En-têtes et pieds de page DOCX | `extract/office.rs` | 2.1 |
| Texte des images DOCX/PPTX (OCR) | `extract/office.rs`, `extract/ocr.rs` | 2.2 |
| Pages et images à l'envers | `extract/ocr.rs`, `watch/win32.rs` (GDI+) | 2.3 |
| Images PDF `ICCBased` | `extract/pdf.rs` | 2.4 |
| Cache OCR : clés et purge | `extract/ocr.rs` | 2.5 |
| Fautes dans le suffixe | `query/fuzzy.rs`, `query/plan.rs` | 3 |
| WAND : mesuré, écarté | `bench/src/suite.rs` | 4 |
| Formats d'Excel dans l'aperçu | `extract/numfmt.rs`, `extract/document.rs` | 5 |
| Diapositives à leur place | `extract/document.rs`, `app/src/document.rs`, `ui/src/explorer/Office*.vue` | 6 |

---

## 1. `MANIFEST` version 4 : la version de l'extraction

**Le problème.** L'indexation est incrémentale : un fichier dont la taille et la date
n'ont pas changé n'est pas relu. Mais ce jalon change ce que l'extraction tire d'un
fichier *inchangé* (un DOCX avec un en-tête donne maintenant plus de texte). Sans rien
faire, l'index garderait l'ancien texte pour toujours, et pire : les **extraits**, qui
relisent le fichier avec le nouveau code, ne correspondraient plus aux positions de
l'index (les numéros de paragraphes seraient décalés).

**La solution.** Une constante `extract::VERSION` (1 au jalon 19), à augmenter dès
qu'un fichier inchangé donnerait un autre texte. Le `MANIFEST` la note :

```text
"IXFMAN\r\n" · version u32 = 4 · génération u64
varint nombre de racines · chemins
u8 options (bit 0 = OCR)
varint version de l'extraction        ◄── nouveau
varint nombre de segments · …         (comme la version 3)
… échecs · CRC-32
```

À l'ouverture, l'écrivain compare ce numéro au sien. S'ils diffèrent, il reconstruit
l'index **d'un seul coup** (`Rebuild::ExtractionChanged { found }`), exactement comme
quand l'option OCR change (jalon 5) : l'ancien index reste lisible jusqu'au `MANIFEST`
du nouveau. Le CLI l'annonce (« index construit par une lecture des fichiers plus
ancienne (version 0, actuelle 1) : reconstruction complète »), l'application aussi
(« lecture des fichiers améliorée : reconstruction de l'index »).

**Pourquoi pas une version par fichier ?** Elle permettrait de ne relire que les DOCX,
par exemple. Mais elle coûterait un champ dans chaque document des segments (donc un
changement de leur format) pour un événement rare, et il faudrait savoir, pour chaque
changement du code, quels types de fichiers il touche. Tout reconstruire est simple et
sûr ; c'est ce que fait déjà le changement de l'OCR.

**Compatibilité.** Un manifeste v3 (jalon 18) est lu avec une extraction notée 0 :
périmée, donc reconstruite au premier `index` ou au premier démarrage du watcher. Un
programme du jalon 18 refuse un manifeste v4 sans y toucher. Test :
`core/tests/incremental.rs` (un index noté avec une autre version est reconstruit), et
`store/manifest.rs` (v3 relu, v4 aller-retour).

## 2. L'extraction

### 2.1 En-têtes et pieds de page DOCX

`word/header1.xml`, `word/footer2.xml`… sont lus **après** le corps et les notes : ainsi
les numéros des paragraphes du corps ne bougent pas, et un extrait du corps reste au
même endroit. Ordre : en-têtes par numéro, puis pieds de page. Un en-tête identique à un
autre (première page, pages paires et impaires ont souvent le même texte) n'est compté
qu'une fois, pour ne pas gonfler le score BM25 de ses mots.

### 2.2 Texte des images des DOCX et PPTX (avec l'OCR)

Une capture d'écran collée dans un cours, un tableau photographié dans une diapo : leur
texte était invisible. Avec l'OCR activé (`--ocr`, ou le réglage), chaque image
(`<a:blip r:embed>`, ou `<v:imagedata r:id>` des anciens documents) est lue par
Tesseract, et son texte est ajouté **à l'unité qui la contient** : son paragraphe pour un
DOCX, sa diapo pour un PPTX. Une recherche tombe donc sur la bonne diapo.

Garde-fous :

- une même image n'est lue et comptée qu'**une fois par document** (le logo répété sur
  chaque diapo) ;
- ignorées : les dessins EMF/WMF/SVG (Tesseract ne les lit pas), les images de moins de
  2 Kio (`MIN_IMAGE` : icônes, puces), au-delà de 30 images par document
  (`MAX_OCR_IMAGES` : chacune coûte une seconde ou plus), et les images des en-têtes et
  des dispositions (décor) ;
- une image illisible ne fait pas échouer le document : elle ne donne aucun texte.

Pour les extraits, le document est relu ; le texte des images vient alors du **cache
OCR** (section 2.5), dont la clé désigne l'image dans l'archive
(`…|part word/media/image1.png`). Une image absente du cache ne donne aucun texte plutôt
que de relancer Tesseract pendant une recherche.

### 2.3 Pages et images à l'envers

Au jalon 4, une page scannée à l'envers donnait du charabia (`--psm 1` n'y changeait
rien), alors qu'une page tournée de 90° était bien lue. Désormais :

1. chaque lecture demande aussi à Tesseract la **confiance** de chaque mot (sortie `tsv`,
   dans le même passage : pas de coût en plus) ;
2. si la moyenne est sous **60** (`LOW_CONFIDENCE`), on demande l'orientation au modèle
   `osd` (`--psm 0`, installé avec Tesseract) ;
3. s'il répond `Rotate: 180`, l'image est **retournée** puis relue, et on garde la
   lecture **la plus confiante** des deux : jamais pire qu'avant.

Mesure sur `tableau_rolle.png` : confiance 91,8 à l'endroit, 32,5 à l'envers.

**Retourner l'image** : les pages de PDF sont décodées par IndexFiles en PNM (jalon 4) ;
un PNM se retourne en inversant l'ordre de ses pixels, en Rust, sans bibliothèque (un
`P4` noir et blanc devient un `P5` gris : un octet par pixel est plus simple à retourner
qu'un bit). Les autres images (PNG, JPEG, TIFF, BMP, GIF) sont retournées par **GDI+**,
la bibliothèque d'images de Windows (`GdipCreateBitmapFromFile`,
`GdipImageRotateFlip`, `GdipSaveImageToFile` en PNG), dans `watch/win32.rs` avec un
commentaire `SAFETY` par bloc. Aucune dépendance ajoutée.

Ce décodage se fait **dans le processus**, contrairement à l'OCR (sous-processus) : c'est
pourquoi il n'est demandé que pour une image déjà passée à Tesseract, mal lue, et que
Tesseract lui-même juge à l'envers. Une image qu'aucun des deux ne sait retourner (JPEG
2000, WebP) garde sa première lecture.

Fixtures : `tests/fixtures/ocr_envers/` (une image et une page de PDF à l'envers,
fabriquées avec Chrome, voir `tests/fixtures/README.md`). Dans un dossier à part : les
tests de `ocr/` comptent ses fichiers.

### 2.4 Images PDF en `[/ICCBased]`

Le décodeur d'images de PDF (jalon 4) ne comprenait que `DeviceGray` et `DeviceRGB`.
Chrome et beaucoup de logiciels de scan écrivent `[/ICCBased <profil>]` (un profil de
couleur) : ces pages étaient ignorées. Le nombre de composantes est maintenant lu dans le
`/N` du profil ; `CalGray` et `CalRGB` sont traités comme leurs équivalents simples. Pour
l'OCR, la nuance exacte de couleur ne compte pas. C'est sans doute une partie des
70 pages « dans un encodage non géré » du jalon 4 ; non vérifié sur les vrais cours
(les CCITT et JBIG2 restent non gérés).

### 2.5 Cache OCR : clés et purge

Le cache (`<index>/ocr/`, jalon 4) a changé de clé. La première ligne d'une entrée
commence maintenant par `ocr2|<langues>|`, puis l'identité du fichier :
`ocr2|fra+eng|C:\cours\scan.pdf|1234|5678|page 3`. Le préfixe `ocr2` change avec la façon
de lire (une page à l'envers est maintenant bien lue) : les anciennes entrées ne sont
plus jamais lues.

En passant, un **bogue** : avant, les langues étaient ajoutées *à la fin* de la clé, et
la purge (qui supprime les entrées des fichiers disparus ou modifiés) ne savait pas
relire ces clés : elle n'a jamais rien supprimé. Son test écrivait la clé sans les
langues, d'où un test vert. La purge lit maintenant les deux formats et supprime les
anciennes entrées.

## 3. Fautes dans le suffixe

**Le problème** (noté au jalon 3) : l'index ne garde que des **racines**
(`convolution` → `convolu`). La recherche approchée cherche, pour le mot tapé, les
termes de l'index à distance 1 ou 2. Or une faute dans le suffixe empêche le
raciniseur de reconnaître ce suffixe : `convolutoin` n'a aucune fin connue, garde ses
11 lettres, et reste à distance 4 de `convolu`. Rien n'est trouvé.

**La solution** (`query::fuzzy::suffix_repairs`) : si la fin du mot tapé est à **une**
faute (distance OSA 1 : une lettre changée, ajoutée, retirée, ou deux voisines
échangées) d'un **suffixe courant**, on la remplace par ce suffixe, puis on racinise le
mot réparé exactement comme à l'indexation, et on cherche cette racine à distance 1.

```
convolutoin  → fin « toin » ≈ « tion »  → convolution → racine convolu  ✓
traitemnet   → fin « mnet » ≈ « ment »  → traitement  → racine trait    ✓
convergance  → fin « ance » ≈ « ence »  → convergence → racine converg  ✓
```

La liste : environ 80 suffixes, français et anglais (`tion`, `ment`, `ence`, `ité`,
`ique`, `able`, `eur`, `ing`, `ness`, `ity`…), de **trois lettres au moins** : à une
faute près, un suffixe de deux lettres ressemblerait à n'importe quelle fin de mot. Le
mot tapé est comparé **sans accents**, mais réparé **avec** l'accent du suffixe
(`continuitee` → `continuité`) : c'est le suffixe accentué que le raciniseur français
reconnaît.

Garde-fous contre le bruit : seulement pour un mot de 7 lettres au moins, tout en
lettres, dont la base (ce qui précède le suffixe) garde 4 lettres ; une fin déjà égale
à un suffixe n'est pas « réparée » ; jamais dans une phrase exacte (comme le reste de la
recherche approchée). Les termes ajoutés sont comptés dans `Correction::terms`, et la
correction est annoncée comme les autres.

**Mesure** (`core/tests/fautes.rs`, ignoré par défaut) : l'essai du jalon 3 refait sur
un index réaliste (les listes de mots Snowball, `tests/fixtures/stem/`), 30 fautes
réelles. Le bon document est trouvé **27 fois sur 30, au lieu de 17**.

```
cargo test -p indexfiles-core --release --test fautes -- --ignored --nocapture
```

## 4. WAND : mesuré, écarté

WAND (noté au jalon 3) saute les documents qui ne peuvent pas entrer dans les *k*
meilleurs, pour accélérer les requêtes OU. Avant de l'écrire, j'ai mesuré le cas qu'il
accélère : deux requêtes OU lourdes ajoutées à la suite `rust` du banc d'essai
(`iterator OR string OR vector`, et 5 mots très fréquents
`returns OR iterator OR value OR type OR function`).

Résultat sur la doc Rust : la pire, l'OU de 5 mots très fréquents, prend **36 ms**,
dont **17 ms** de calcul des scores, la seule part que WAND réduit. Les requêtes ET
restent sous 4 ms. Gagner au mieux une dizaine de millisecondes sur une requête rare ne
justifie pas un algorithme qui complique le classement (bornes par terme dans les
segments, donc un changement de format). Écarté ; les requêtes restent dans la suite
pour le suivre.

## 5. Les formats d'Excel dans l'aperçu (`extract/numfmt.rs`)

Une cellule d'Excel garde une **valeur** (`45231.5`) et un **code de format**
(`dd/mm/yyyy hh:mm`, `#,##0.00 "€"`, `0%`). L'aperçu du jalon 16 montrait la valeur
brute : une date devenait `45231.5`, un pourcentage `0.125`. Le module `numfmt` applique
maintenant le code, écrit de zéro :

- **sections** séparées par `;` (positif ; négatif ; zéro ; texte), la section négative
  montrant la valeur absolue ;
- **nombres** : `0`, `#`, `?`, décimales, séparateur de milliers, `,` final (divise par
  mille), `%`, notation `E+00` ;
- **dates et heures** : `yy`, `yyyy`, `m` à `mmmmm`, `d` à `dddd`, `h`, `ss`, `AM/PM`,
  durées `[h]`, `[mm]`, `[ss]` ; `m` veut dire *minutes* après une heure ou avant des
  secondes, *mois* sinon ;
- **littéraux** : `"texte"`, `\x`, `_x`, `*x` (ignoré), monnaies `[$€-40C]` ; couleurs
  (`[Red]`) ignorées ;
- les **formats intégrés** (numéros 0 à 49 de la norme ECMA-376), la date courte en
  `jj/mm/aaaa` comme Excel en français ;
- **rendu français**, comme le Windows de l'auteur : virgule décimale, espace fine
  insécable pour les milliers, mois et jours en français.

**Les dates d'Excel** comptent les jours depuis le « 0 janvier 1900 », avec un défaut
repris de Lotus 1-2-3 : le **29 février 1900**, qui n'a jamais existé, a le numéro 60, et
tout ce qui suit est décalé d'un jour. Les classeurs des anciens Mac
(`<workbookPr date1904="1"/>`) comptent depuis 1904, sans ce défaut. Les deux sont
gérés.

Un code non compris (conditions `[>100]`, fractions `# ?/?`, secondes décimales) donne
`None` : l'aperçu montre alors la valeur brute plutôt qu'un affichage inventé.
L'**index** n'est pas touché (il indexe toujours les cellules telles qu'écrites), d'où
`extract::VERSION` inchangée pour cette partie.

## 6. Les diapositives à leur place

Le jalon 16 montrait une diapo comme une page : titre, puis les paragraphes à la suite.
Une diapo à deux colonnes, ou avec une légende sous une image, perdait sa forme.

### 6.1 Côté cœur (`extract/document.rs`)

Chaque forme (zone de texte, image, tableau) a une place : son `<a:xfrm>` (`a:off`,
`a:ext`, en EMU, 12 700 par point). Mais le plus souvent, un **espace réservé** (titre,
corps) n'en a pas dans la diapo : il hérite de sa **disposition**
(`slideLayoutN.xml`, cherché par numéro `idx`, puis par type), et sinon du **masque**
(par type). L'**ancrage** vertical du texte (`<a:bodyPr anchor>`) s'hérite de la même façon, mais à part : la disposition donne souvent la place sans l'ancrage, que le masque donne (le titre du masque de PowerPoint est centré). Les formes **groupées** sont ramenées du repère du groupe (`chOff`,
`chExt`) à celui de la diapo, groupe par groupe.

Le résultat, `Section::layout` (une `SlideLayout`) :

| Champ | Sens |
|---|---|
| `width`, `height` | taille de la diapo, en points (960 × 540 pour du 16:9) |
| `title_size` | taille du titre, d'après le masque (`<p:txStyles>`), en centièmes de point |
| `frames[]` | une `Frame` par forme : `x`, `y`, `w`, `h` en **dix-millièmes** de la diapo (bornés : un cadre peut déborder, pas à l'infini), `blocks` (l'intervalle de ses blocs dans `section.blocks`), `title`, `font_scale` (la réduction décidée par PowerPoint, `normAutofit fontScale`), `anchor` (haut, milieu, bas) |

Chaque paragraphe porte aussi son **alignement** et sa **taille** (le `sz` de ses
passages, sinon celle du masque pour son niveau de liste).

Pourquoi des **dix-millièmes de la diapo** plutôt que des EMU ou des points ?
L'interface dessine la diapo à la largeur de l'aperçu : des fractions se posent
directement en pourcentages, quelle que soit la taille de la diapo.

**Règle du tout ou rien** : si une seule forme n'a pas trouvé sa place (ni dans la
diapo, ni dans sa disposition, ni dans le masque), la diapo garde la **lecture
linéaire** (`layout: None`) : mieux vaut une diapo lisible qu'une diapo dont un cadre
manque. Ni couleurs ni fonds : le texte reste sombre sur une diapo claire (lire les
couleurs du texte sans celles du fond donnerait du blanc sur blanc).

Tests : `diapos_de_powerpoint_a_leur_place` (la fixture enregistrée par PowerPoint, dont
les places et l'ancrage du titre viennent du masque), `diapos_groupes_et_repli` (place propre, groupe,
réduction, ancrage, alignement, taille, forme vide sans cadre, repli linéaire).

### 6.2 Côté application et interface

`crates/app/src/document.rs` transmet la mise en page (`LayoutView`, `FrameView`, plus
`align` et `size` des paragraphes et `size` des passages), en JSON camelCase.

Dans l'interface, les blocs sont sortis d'`OfficeView.vue` dans **`OfficeBlocks.vue`**,
pour servir à la fois à la lecture linéaire et dans chaque cadre. Une diapo placée est
dessinée ainsi :

- un cadre blanc au **rapport de la diapo** (`aspect-ratio: 960 / 540`), déclaré
  `container-type: inline-size` ;
- une variable `--pt` qui vaut **un point de la diapo** en largeur de ce conteneur
  (`100 / 960 cqw`) : toutes les tailles (texte, marges intérieures de 7,2 et 3,6 pt
  comme dans PowerPoint) s'écrivent `calc(var(--pt) * N)` et suivent la largeur de
  l'aperçu, sans JavaScript ni mesure ;
- chaque cadre en `position: absolute`, placé en pourcentages, en colonne flexible
  ancrée en haut, au milieu ou en bas ; son texte réduit par `font_scale` ;
- une image placée remplit son cadre (`object-fit: contain`).
- **une diapo qui déborde s'allonge** au lieu d'être coupée (règle du jalon 16) : après le
  dessin, et à chaque changement de largeur (`ResizeObserver`), le bas du cadre le plus
  long est mesuré ; s'il dépasse la diapo, l'enveloppe blanche reçoit un `padding-bottom`
  d'autant. La diapo elle-même garde son rapport exact : allonger directement une boîte en
  `aspect-ratio` (hauteur minimale) l'élargissait aussi, la hauteur minimale étant reportée
  sur la largeur. Les cadres ancrés au milieu ou en bas utilisent `safe center` et
  `safe flex-end` : un texte trop long déborde vers le bas, jamais au-dessus du cadre.

Le texte passe toujours par l'interpolation de Vue (jamais `v-html`). Le faux pont de
`tools/apercu-ui` contient une diapo placée (titre, corps à puces réduit à 90 %, indices
plus petits, image, légende), en premier dans la scène `viewer`. `long=N` ajoute N puces
qui font déborder le corps ; `doc=file:///…json` montre un vrai `DocumentView` (la
sortie de `document::view`, sérialisée) à la place du document inventé. Rendus faits :
diapo placée (sombre, 1120 px ; clair, 760 px), diapo qui déborde, classeur, document
Word, et la vraie sortie de `td_series.pptx`.

```
tools/apercu-ui/rendre.sh diapo "win=explorer&scene=viewer&row=9" 1120 720 1 dark
tools/apercu-ui/rendre.sh longue "win=explorer&scene=viewer&row=9&long=14" 1120 1000 1 dark
```

Vérifié hors écran seulement (Chrome headless), comme les jalons précédents : **jamais
vu dans la vraie fenêtre**, ni sur un vrai cours en PPTX.

## 7. Tests

362 tests verts (`cargo test --workspace`), clippy sans avertissement. Ajoutés :

- `store/manifest.rs`, `tests/incremental.rs` : v4, v3 relu, reconstruction quand
  l'extraction change ;
- `extract/office.rs` : en-têtes et pieds (ordre, doublons), images OCR (paragraphe,
  diapo, petite image, EMF, une fois par document) ; `tests/office_ocr.rs` avec le vrai
  Tesseract (ignoré avec un message s'il n'est pas installé) ;
- `extract/ocr.rs` : lecture du `tsv`, retournement des PNM (gris, couleur, noir et
  blanc), clés du cache et purge des anciennes ; page et image à l'envers relues ;
- page « scannée » en `ICCBased`, à l'envers (`tests/office_ocr.rs`, `scan_rolle_envers.pdf`) ;
- `query/fuzzy.rs`, `query/mod.rs` : réparation des suffixes, recherche en mémoire et
  sur disque ; `tests/fautes.rs` (mesure, ignoré) ;
- `extract/numfmt.rs` : sections, nombres, dates, 1900 et 1904, littéraux, monnaies,
  codes refusés ;
- `extract/document.rs`, `app/src/document.rs` : mise en page des diapositives.

## 8. Comment l'essayer

1. **Réinstaller** l'application avec l'installeur du jalon 19
   (`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`). Au premier démarrage,
   l'index est **reconstruit en entier** (manifeste v4) : c'est normal (message
   « lecture des fichiers améliorée : reconstruction de l'index »). Avec l'OCR activé, la reconstruction relit les images (le cache OCR
   aide pour les PDF déjà lus, pas pour les images des DOCX et PPTX, qui sont nouvelles).
2. **En-têtes** : chercher un mot qui n'apparaît que dans l'en-tête ou le pied de page
   d'un DOCX.
3. **Texte des images** (OCR activé) : chercher un mot écrit dans une capture d'écran
   collée dans un DOCX, ou dans une image d'une diapo.
4. **Page à l'envers** : un PDF scanné tête en bas ; son texte doit être trouvé.
5. **Fautes** : `convolutoin`, `traitemnet`, `convergance`, `probabilté` doivent trouver
   le bon mot ; la ligne « Recherche approchée : … » le dit (explorateur).
6. **Excel** : ouvrir l'aperçu (Espace) d'un classeur avec des dates, des pourcentages
   et des montants ; ils doivent ressembler à ce qu'affiche Excel.
7. **PowerPoint** : l'aperçu (Espace) d'une présentation ; titres et zones de texte à
   leur place, la taille du texte suivant la largeur de la fenêtre. Une diapo trop
   complexe (forme sans place) reste en lecture linéaire.

En CLI, sur un dossier de test :

```
cargo run -q -p indexfiles-cli -- index <dossier> --ocr --index-dir <tmp>
cargo run -q -p indexfiles-cli -- search "convolutoin" --index-dir <tmp>
```

## 9. Ce qui reste

- Les pages de PDF en **CCITT** et **JBIG2** (fax, scanners de bureau) restent non
  décodées.
- Les **couleurs et fonds** des diapositives ne sont pas dessinés ; ni les formes
  géométriques sans texte, ni les tableaux à leur taille exacte.
- Les **graphiques** d'Excel et de PowerPoint ne sont pas montrés.
- WAND : à reconsidérer seulement si une requête OU devient lente sur un vrai index.
- Rien de ce jalon n'a été vu dans la vraie fenêtre.
