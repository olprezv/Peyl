# Jalon 20 : pages scannées rendues par Windows, diapositives en couleurs, graphiques

Ce jalon reprend les trois pistes de `docs/jalon19.md`, section 9 :

1. les pages scannées que l'OCR ne savait pas lire (images en CCITT, JBIG2…) ;
2. les couleurs et les fonds des diapositives, et les formes sans texte ;
3. les graphiques d'Excel, de PowerPoint et de Word dans l'aperçu.

Branche `jalon20`, fusionnée dans `main`. Rien n'a été poussé sur GitHub : `origin/main`
reste au jalon 19.

| Partie | Fichiers | Section |
|---|---|---|
| Pages rendues par Windows pour l'OCR | `extract/pdf.rs`, `extract/ocr.rs`, `icons.rs`, `watch/win32.rs` | 1 |
| Couleurs de DrawingML | `extract/color.rs` (nouveau) | 2.1 |
| Diapositives en couleurs | `extract/document.rs` | 2.2 à 2.5 |
| Graphiques | `extract/chart.rs` (nouveau), `extract/document.rs` | 3 |
| Interface | `ui/src/explorer/OfficeView.vue`, `OfficeBlocks.vue`, `ChartView.vue` (nouveau) | 2.6, 3.4 |

---

## 1. Les pages scannées que l'OCR ne savait pas lire

### 1.1 Le problème

Au jalon 4, une page scannée passait à l'OCR par **son image intégrée** : IndexFiles la
décode lui-même (JPEG et JPEG 2000 passés tels quels, Flate décompressé en PNM). Les
autres encodages (CCITT des fax et des scanners noir et blanc, JBIG2, espaces de couleur
indexés…) donnaient une page « non prise en charge ». Sur votre dossier Documents :
**70 pages sur 337**.

Écrire un décodeur CCITT est faisable (quelques centaines de lignes) ; JBIG2 est beaucoup
plus gros (codage arithmétique, dictionnaires de symboles). Et la mesure du jalon 4
montrait que CCITT et JBIG2 n'expliquaient qu'**un seul** des fichiers en cause : les
autres pages avaient d'autres encodages, inconnus.

### 1.2 La solution : rendre la page avec Windows

Depuis le jalon 14, IndexFiles demande déjà à Windows de dessiner les pages de PDF pour
les vignettes (`Windows.Data.Pdf`, en WinRT écrit à la main dans `watch/win32.rs`). Ce
moteur décode tous les encodages du format PDF. Désormais, quand une page scannée a une
image qu'IndexFiles ne sait pas décoder (ou trop grande), **la page entière est rendue
par Windows** en PNG, puis lue par Tesseract.

- **Taille** : 3 300 pixels de grand côté (environ 280 points par pouce pour une page A4),
  borné par `MAX_OCR_RENDER` (3 500). Les vignettes, elles, restent bornées à 2 048.
- **Numérotation** : lopdf compte les pages à partir de 1, Windows à partir de 0.
- **Cache d'abord** : le rendu coûte cher. `Ocr::recognize_lazy` regarde le cache OCR
  avant de fabriquer l'image ; une page déjà lue n'est jamais rendue de nouveau. Pour les
  extraits (lecteur de cache seul), rien n'est jamais rendu.
- **Nuage** : un fichier resté dans le nuage (OneDrive) n'est jamais rendu (il serait
  téléchargé), comme pour les vignettes.
- **Statistiques** : `OcrStats::rendered_pages`, affiché par le CLI (« page(s) rendue(s)
  par Windows »). Une page que Windows n'a pas su rendre non plus reste comptée « non
  prise en charge ».

**Dans le processus.** Contrairement à Tesseract (un sous-processus), le moteur PDF de
Windows tourne dans le processus de l'indexeur : un PDF piégé qui ferait planter ce moteur
ferait planter l'indexation. C'est le même compromis que pour GDI+ au jalon 19 : il n'est
appelé que pour une page qui en a besoin (scannée, image non décodable), et l'application
l'utilise déjà pour les vignettes depuis le jalon 14.

**Version de l'extraction.** Un fichier inchangé donne maintenant plus de texte (avec
l'OCR) : `extract::VERSION` passe à 2, et l'index est reconstruit au premier lancement
(`Rebuild::ExtractionChanged`, jalon 19). Le format du `MANIFEST` ne change pas (v4).

### 1.3 Mesures

Sur `C:\Users\moi\Documents` (1 065 fichiers), avec l'OCR, vers un index temporaire :

| | Jalon 4 | Jalon 20 |
|---|---|---|
| Pages scannées non prises en charge | 70 | **0** |
| Pages rendues par Windows | – | **70** |

Les 70 pages rendues sont exactement les 70 pages d'avant. Le temps total (934 s, contre
170 s au jalon 4) **n'est pas comparable** : il compte aussi l'OCR des images des DOCX et
PPTX ajouté au jalon 19 (401 lectures au lieu de 289), et le portable compilait en même
temps.

**Fixture** : `tests/fixtures/ocr_rendu/scan_ccitt.pdf`, une page dont l'image est en
CCITT G4, sans texte (fabrication : `tests/fixtures/README.md`). Le test
`ocr_pages_rendues_par_windows` vérifie qu'elle est rendue, lue (« Rolle »), puis relue
depuis le cache sans nouveau rendu. **JBIG2 n'a pas de fixture** (aucun outil sur ce
portable n'en produit) : il n'est vérifié que par la mesure ci-dessus, s'il fait partie
des 70 pages.

## 2. Les diapositives en couleurs

### 2.1 Les couleurs de DrawingML (`extract/color.rs`)

Une couleur d'Office est rarement écrite en clair. Le plus souvent, c'est une **couleur du
thème** modifiée :

```xml
<a:schemeClr val="accent1"><a:lumMod val="75000"/></a:schemeClr>   <!-- accent 1, plus sombre 25 % -->
```

Pour la retrouver, trois étapes :

1. **le thème** (`ppt/theme/theme1.xml`, `<a:clrScheme>`) : douze couleurs nommées
   (`dk1`, `lt1`, `dk2`, `lt2`, `accent1` à `accent6`, `hlink`, `folHlink`) ;
2. **la table de correspondance** du masque (`<p:clrMap bg1="lt1" tx1="dk1" …>`) : `tx1`
   (le texte) et `bg1` (le fond) désignent l'une de ces couleurs. Un thème sombre les
   inverse. Une disposition ou une diapo peut la remplacer (`<a:overrideClrMapping>`) ;
3. **les modificateurs**, dans l'ordre : `lumMod`, `lumOff`, `satMod`, `satOff` (en TSL :
   teinte, saturation, luminosité), `tint` et `shade` (vers le blanc ou le noir, en
   valeurs linéaires, comme PowerPoint). La transparence est ignorée.

Structures : `ColorSpec` (la couleur telle qu'écrite : base et modificateurs),
`ColorReader` (la lit au fil des événements XML, élément vide ou non), `Theme` (couleurs
et styles de remplissage du thème), `ColorMap`, et `Palette` (thème et correspondance),
dont `resolve` rend un `0xRRGGBB` ou `None`. Vérifié sur les valeurs de PowerPoint :
« Bleu, accentuation 1, plus sombre 25 % » donne bien `2F5597`.

**`phClr`**, la « couleur de l'espace réservé », sert dans les styles du thème : un style
de remplissage dit « uni, de la couleur `phClr` », et c'est la forme qui donne la couleur
(`<a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef>`).

### 2.2 Le fond de la diapo

Le fond est celui de la diapo (`<p:bg>`), sinon de sa disposition, sinon du masque, sinon
`bg1`. Il s'écrit de deux façons :

- `<p:bgPr>` : uni (`solidFill`), dégradé (dessiné uni, de la couleur **moyenne** de ses
  arrêts), aucun, ou image et motif (impossibles à dire) ;
- `<p:bgRef idx="1001">` : un style de fond du thème (1001 et plus : `bgFillStyleLst`),
  dans la couleur donnée.

### 2.3 Les formes

Pour chaque forme, en plus de sa place (jalon 19) :

| Champ de `Frame` | D'où il vient |
|---|---|
| `fill` | `<p:spPr>` (`solidFill`, `gradFill` → moyenne, `noFill`), sinon `<p:style><a:fillRef>` (le style du thème, dans la couleur de la référence) |
| `line` | `<a:ln>` de `spPr` (couleur, épaisseur `w`, 0,75 pt par défaut), sinon `<a:lnRef>` (½, 1 ou 1½ pt selon le style) |
| `geometry` | `<a:prstGeom prst>` : rectangle, rectangle arrondi, ellipse, ou autre |
| `text_color` | `<a:fontRef>` du style, sinon la couleur du masque pour ce type de texte (`<p:txStyles>` : titres, corps, autres), sinon `tx1` |

Chaque passage de texte peut avoir sa couleur (`Run::color`, `<a:rPr><a:solidFill>`), et
celle du titre vient de son premier passage coloré.

**Les formes sans texte** (un bandeau, un cercle de couleur) ne donnaient aucun cadre
jusqu'ici. Elles en ont un maintenant, avec des blocs vides, si elles sont simples
(rectangle, rectangle arrondi, ellipse) et visibles (remplies ou contournées). Les autres
(étoiles, flèches, formes libres) sont ignorées : les dessiner exigerait la géométrie de
chacune des quelque 180 formes prédéfinies. Une forme sans texte qui n'a pas de place
n'empêche plus rien : seules les formes à contenu comptent pour la règle du « tout ou
rien » du jalon 19.

### 2.4 Le garde-fou, diapo par diapo

Une couleur fausse est pire que pas de couleur : un texte blanc sur un fond qu'on croit
blanc disparaît. Donc, **par diapo**, les couleurs ne sont gardées que si :

- le fond est connu (pas d'image ni de motif, couleurs toutes résolues) ;
- chaque couleur d'un texte ou d'un remplissage sous du texte est résolue ;
- chaque texte reste **lisible** sur ce qui est sous lui (le remplissage de sa forme,
  sinon le fond) : contraste du WCAG d'au moins **1,5**. Bas exprès : PowerPoint laisse
  l'auteur choisir, on ne refuse que l'invisible.

**Exception** (trouvée sur vos fichiers, section 2.5) : quand une image dessinée avant
recouvre au moins la moitié d'un cadre de texte sans remplissage, le vrai fond du texte
est cette image (un titre blanc sur une photo pleine page). On ne sait pas la juger : le
contraste n'est pas vérifié pour ce cadre.

Sinon, `settle_colors` retire tout : couleurs des passages, remplissages, contours,
formes sans texte, et `SlideLayout::background` vaut `None`. La diapo est dessinée comme
au jalon 19, texte sombre sur blanc. En lecture linéaire (diapo non placée), les
couleurs des passages sont toujours retirées.

### 2.5 Sur vos fichiers

Lecture seule de tous les PPTX, DOCX et XLSX de Documents et de Téléchargements
(`D:\Basics`) : 85 fichiers, **aucune erreur**.

| Diapositives | Nombre |
|---|---|
| en tout | 387 |
| placées (jalon 19) | 386 |
| en couleurs, avant l'exception de la section 2.4 | 317 (82 %) |
| **en couleurs** | **336 (87 %)** |
| formes sans texte dessinées | 103 |

Des 50 diapos restées sans couleurs : 26 ont un fond en image ou en motif (dans la diapo,
sa disposition ou son masque), 1 a une couleur introuvable, et environ 23 ont un texte
jugé illisible. Pour ces dernières, il s'agit sans doute d'un texte posé sur une image du
masque, qu'on ne voit pas depuis la diapo.

### 2.6 L'interface

Les couleurs arrivent en **nombres** (`0xRRGGBB`) et `rgbCss` (`ui/src/api.ts`) les écrit
`#rrggbb` : aucun texte venu du document n'entre jamais dans un `style`. Dans
`OfficeView.vue`, l'enveloppe de la diapo prend le fond, et chaque cadre prend :

- son remplissage (`background-color`) et son contour (`border`, épaisseur en points de
  la diapo, via `--pt`) ;
- sa forme : `border-radius: 50%` pour l'ellipse, un sixième du petit côté pour le
  rectangle arrondi (la valeur par défaut de PowerPoint) ;
- sa couleur de texte (`color`), que les passages colorés remplacent (`OfficeBlocks.vue`,
  seulement dans une diapo placée).

## 3. Les graphiques

### 3.1 Où ils sont

Chaque graphique a sa propre partie (`charts/chart1.xml`, DrawingML Chart, préfixe `c:`),
désignée par une relation :

| Format | Chemin |
|---|---|
| DOCX | `<c:chart r:id>` dans le texte → `word/_rels/document.xml.rels` → `word/charts/chartN.xml` |
| PPTX | `<c:chart r:id>` dans un `graphicFrame` → relations de la diapo → `ppt/charts/chartN.xml` |
| XLSX | feuille → `<drawing r:id>` → `xl/drawings/drawingN.xml` → `<c:chart r:id>` → `xl/charts/chartN.xml` |

Le graphique devient un bloc (`Block::Chart { index }`, données dans
`Document::charts`) : à sa place dans le texte (Word), dans le cadre de sa forme
(PowerPoint, il se place donc comme une image), ou sous les cellules de sa feuille
(Excel).

### 3.2 Les données (`extract/chart.rs`)

Un graphique garde une **copie de ses données** (`<c:numCache>`, `<c:strCache>`) à côté de
la référence vers les cellules (`Feuil1!$B$2:$B$5`). On lit cette copie : c'est elle
qu'Office affiche, et on n'ouvre jamais le classeur incorporé.

| Champ de `Chart` | D'où il vient |
|---|---|
| `kind` | l'unique type de `<c:plotArea>` : barres (`barDir` : `bar` horizontal, `col` vertical), courbes, aires, secteurs, anneaux ; les variantes 3D dessinées à plat |
| `grouping` | `<c:grouping>` : groupé, empilé, empilé à 100 % |
| `title` | le texte riche de `<c:title>` du graphique (pas celui des axes) ; titre automatique : le nom de la seule série ; rien si `autoTitleDeleted` |
| `categories` | `<c:cat>` de la première série, avec son format de nombre ou de date (`numfmt` du jalon 19 : des dates en catégories s'affichent en dates) |
| `series` | nom (`<c:tx>`), valeurs par indice (`<c:pt idx>` ; un point absent reste vide), couleur (`<c:spPr><a:solidFill>` de la série, pas son contour), couleur de chaque secteur (`<c:dPt>`) |

Sans couleur écrite, les séries (et les secteurs) prennent les couleurs d'accentuation du
thème dans l'ordre, comme le style par défaut d'Office. Le thème est celui du document
(`word/theme`, `xl/theme`, ou celui de la diapo).

**Non montrés, mais comptés** (`Document::skipped_charts`, dit sous l'aperçu) : les
graphiques combinés (barres et courbe ensemble), les nuages de points, radars, bulles,
boursiers, surfaces, et ceux d'Office 2016 (`chartEx` : cascade, entonnoir, carte
proportionnelle…). Bornes : 20 graphiques par document, 12 séries, 200 points.

L'**index** n'est pas touché : les graphiques ne servent qu'à l'aperçu.
`extract::VERSION` ne change pas pour cette partie.

### 3.3 Sur vos fichiers

3 graphiques dans les 85 fichiers, tous montrés.

### 3.4 Le dessin (`ChartView.vue`)

Un SVG écrit avec les gabarits de Vue, sans bibliothèque ni `v-html` (le texte des
titres, catégories et séries passe par l'interpolation), dans un repère de 640 × 360 qui
s'adapte à la largeur :

- **axe des valeurs** : bornes calculées sur les valeurs (ou leurs sommes, empilées ; de
  0 à 100 %, à 100 %), graduations « rondes » (pas de 1, 2, 2,5 ou 5 × 10ⁿ), nombres en
  français ; ligne du zéro marquée ;
- **barres** : groupées côte à côte, ou empilées (positives vers le haut, négatives vers
  le bas) ; en barres horizontales, la première catégorie est en bas, comme dans Office ;
- **courbes et aires** : un tracé par série, interrompu sur un point absent ; points
  marqués jusqu'à 40 catégories ; aires empilées cumulées ;
- **secteurs et anneaux** : la première série, chaque catégorie une part ;
- **catégories** : une étiquette sur deux, trois… quand elles sont trop nombreuses,
  coupées avec « … » ; **légende** sous le graphique s'il y a plusieurs séries (ou des
  secteurs) ; **infobulle** (`<title>`) sur chaque barre et chaque part.

Les textes et les axes prennent la couleur du texte autour (`currentColor`) : le
graphique est lisible sur la page blanche de Word, sur la grille sombre d'un classeur en
thème sombre, et dans le cadre d'une diapo en couleurs. Dans une diapo placée, le
graphique remplit son cadre.

## 4. Tests

373 tests verts (`cargo test --workspace`), clippy sans avertissement. Ajoutés :

- `extract/color.rs` : thème et correspondance (masque sombre), modificateurs (valeurs de
  PowerPoint), styles de remplissage (uni, dégradé, image), contraste ;
- `extract/document.rs` : `diapos_de_powerpoint_en_couleurs` (la fixture : fond blanc,
  titre noir), `diapos_en_couleurs` (présentation complète écrite à la main : masque
  sombre, `bgRef`, forme stylée, ellipse sans texte, étoile ignorée, passage jaune ; fond
  en image et texte illisible → sans couleurs), `texte_blanc_sur_une_photo`,
  `graphiques_des_trois_formats` (DOCX avec un `chartEx` compté, XLSX par le dessin, PPTX
  dans son cadre) ;
- `extract/chart.rs` : histogramme groupé (titre en deux passages, point absent, couleur
  de série et non de contour), barres à 100 %, secteurs (titre automatique, couleur d'un
  point), dates en catégories, combiné et nuage de points refusés ;
- `tests/office_ocr.rs` : `ocr_pages_rendues_par_windows` (CCITT, cache).

Faux pont (`tools/apercu-ui/mock.js`) : une diapo en couleurs (fond sombre, rectangle
arrondi stylé, ellipse, rectangle encadré, passage coloré) et quatre graphiques
(histogramme dans Word, courbes et anneau dans le classeur, barres empilées dans une
diapo). Rendus faits en sombre et en clair :

```
tools/apercu-ui/rendre.sh diapos "win=explorer&scene=viewer&row=9" 1120 1800 1 light
tools/apercu-ui/rendre.sh word "win=explorer&scene=viewer&row=8" 1120 900 1 dark
tools/apercu-ui/rendre.sh classeur "win=explorer&scene=viewer&row=14" 1120 1100 1 dark
```

## 5. Comment l'essayer

1. Fermer l'application, installer `target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`
   (dans `D:\App\IndexFiles`). L'index est **reconstruit** au premier démarrage
   (extraction en version 2).
2. **Pages scannées** (OCR activé dans les réglages) : un PDF scanné en noir et blanc
   (fax, vieux scanner de bureau) ; chercher un mot de la page. En CLI :
   `indexfiles index <dossier> --ocr --index-dir <tmp>` affiche « page(s) rendue(s) par
   Windows ».
3. **Couleurs** : l'aperçu (Espace) d'une présentation à thème coloré : fond, titres,
   formes pleines, cercles et bandeaux. Une diapo à fond en photo reste en noir sur blanc
   (c'est voulu, section 2.4).
4. **Graphiques** : l'aperçu d'un classeur, d'une présentation ou d'un document qui en
   contient. Survoler une barre ou une part donne sa valeur. Sous l'aperçu, une note dit
   combien de graphiques ne sont pas montrés.

## 6. Ce qui reste

- **Rien de ce jalon n'a été vu dans la vraie fenêtre** : tout est vérifié hors écran
  (Chrome headless, faux pont), et par la lecture de vos fichiers (comptes seulement).
- Formes géométriques autres que rectangle, rectangle arrondi et ellipse ; dégradés
  dessinés unis ; fonds en image ; ombres, effets, rotation des formes.
- Graphiques combinés, nuages de points, graphiques d'Office 2016 ; étiquettes de
  données ; axes logarithmiques ; formats de nombre des axes.
- Pas de fixture JBIG2.
