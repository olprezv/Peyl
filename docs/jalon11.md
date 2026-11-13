# Jalon 11 : l'explorateur, deuxième passe

Statut : **terminé**. L'explorateur du jalon 10 devient un outil de tous les jours :
**copier, couper, coller et glisser-déposer**, **onglets** et **arbre des dossiers**,
**icônes et noms de types de Windows**, **filtres `type:` et `modifié:`** dans la
recherche, et **ouverture d'un résultat à la bonne page ou ligne**. Format sur disque
**inchangé**. Les plusieurs dossiers indexés restent pour plus tard (ils changent le
format du `MANIFEST`).

Les décisions prises au début du jalon :

| Question | Choix |
|---|---|
| Contenu | Copier/coller, bonne page, filtres, onglets et arbre, icônes de Windows. Pas plusieurs dossiers indexés. |
| Programmes pour « bonne page » | Détectés seuls : le programme associé au type de fichier, lu dans Windows. |
| Conflit de noms | Jamais d'écrasement : `rapport (2).pdf`, comme l'Explorateur sans sa boîte de dialogue. |

---

## 1. En bref

- **Cœur**, cinq modules neufs :
  - `query/filter.rs` : `type:` et `modifié:`, appliqués avant le classement ;
  - `transfer.rs` : copier, déplacer, sans jamais écraser ni perdre ;
  - `launch.rs` : la ligne de commande qui ouvre un document à sa page ;
  - `icons.rs` et `png.rs` : les icônes de Windows, encodées en PNG par du code écrit de zéro.
- **API Windows** : quinze fonctions de plus dans `watch/win32.rs` (copie,
  déplacement, dates locales, icônes, programme associé), chacune avec son `SAFETY`, et
  quatre structures dont la taille est vérifiée à la compilation.
- **Application** : quatre commandes de plus (icônes, sous-dossiers, transfert,
  annulation), une file de transferts, l'ouverture « au bon endroit » pour les deux
  fenêtres.
- **Interface** : onglets, arbre, presse-papiers interne, glisser-déposer, panneau des
  transferts, icônes partout.
- **Corrigé au passage** : la petite course du renommage notée au jalon 10 (section 3.3).
- **269 tests** (249 avant), tous verts ; deux de plus, lancés à la main (la vraie
  Corbeille, les icônes écrites en PNG pour les regarder).

---

## 2. Les filtres `type:` et `modifié:` (`core/src/query/filter.rs`)

```text
fourier type:pdf                 PDF seulement
td type:pdf,docx                 PDF ou DOCX
cours type:office                docx, docm, pptx, pptm (aussi : word, powerpoint, image, texte)
cours -type:md                   tout sauf le Markdown (NOT type:md aussi)
fourier modifié:2025-09          modifiés en septembre 2025
examen modifié:>=2025-09         depuis septembre 2025
modifié:7j                       les sept derniers jours (3s : trois semaines)
type:pdf modifié:2025-01..2025-06   seulement des filtres : tous les PDF de janvier à juin
```

**Où ils s'appliquent.** Les filtres sont **retirés du texte avant l'analyse
syntaxique** : ce ne sont pas des mots. Ils s'appliquent à toute la requête, comme un `ET`
de plus, même s'il y a des `OR` ailleurs. Le filtrage se fait au même endroit que celui du
dossier (jalon 10), **après l'évaluation booléenne et avant le classement** : le total et
les 50 meilleurs sont ceux des documents filtrés.

```
requête ─► filter::split ─► (mots, filtres)
                 mots ─► parse ─► plan ─► evaluate ─► docs ─► retain(dossier ET filtres) ─► BM25 ─► best
```

**Aucune donnée de plus.** L'index sait déjà le chemin (donc l'extension) et la date de
chaque document (`DocMeta.stamp`, depuis le jalon 5). Le filtre coûte une comparaison par
document trouvé.

**Seulement des filtres.** `type:pdf modifié:7j` n'a pas de mot : la recherche liste alors
tous les documents qui répondent aux filtres, à égalité (score 0), par chemin. C'est une
façon de parcourir l'index par type et par date.

**Les dates sont en heure locale.** « Modifié en septembre 2025 » commence le 1er
septembre à minuit **à ta montre**, pas en temps universel. La conversion passe par
`TzSpecificLocalTimeToSystemTime` (FFI), qui tient compte de l'heure d'été du jour même :
un mois d'été et un mois d'hiver ont chacun le bon décalage. Chaque date désigne un
intervalle `[début, fin)` : `2025` est l'année entière, `>2025-09` commence le 1er
octobre, `>=2025-09` le 1er septembre, `<=2025` finit le 1er janvier 2026. Les dates
impossibles (`2025-02-30`, `2025-13`) sont refusées avec un exemple de ce qui marche.

**Les guillemets protègent** : `"type:pdf"` reste une phrase cherchée telle quelle. Un mot
avec deux-points qui n'est pas un filtre (`std::vec`, `http://…`, `C:\…`) reste un mot.

**Un filtre contre un opérateur.** Retirer `type:pdf` de `fourier AND type:pdf`
laisserait `fourier AND`, une requête incomplète. Le reste est donc nettoyé : opérateurs
orphelins (au début, à la fin, contre une parenthèse ou un autre opérateur) et
parenthèses vides retirés, jusqu'à ce que rien ne change. Et `NOT type:pdf` veut dire
`-type:pdf` : sans cela, le `NOT` serait resté devant le mot suivant et aurait inversé
la recherche (`NOT type:pdf fourier` serait devenu « sans fourier »). Une requête sans
filtre n'est jamais touchée.

**Les filtres ne sont pas surlignés**, et s'appliquent aussi à la recherche par nom
de l'explorateur.

---

## 3. Copier et déplacer (`core/src/transfer.rs`)

### 3.1 Trois règles

1. **Jamais d'écrasement.** Un nom déjà pris dans la destination devient
   `rapport (2).pdf`, avec le numéro avant l'extension (`browse::unique_child`). Et ce
   n'est pas qu'une vérification préalable : la copie de chaque fichier passe par
   `CopyFileExW` avec `COPY_FILE_FAIL_IF_EXISTS`, et chaque déplacement par `MoveFileExW`
   **sans** `MOVEFILE_REPLACE_EXISTING`. C'est le système qui refuse d'écraser, au moment
   même d'écrire : aucune course possible avec un autre programme.
2. **Rien de perdu.** Voir 3.2.
3. **Interruptible.** L'annulation est vue entre deux fichiers, et **pendant** la copie
   d'un gros fichier : la routine de progression de `CopyFileExW` répond
   `PROGRESS_CANCEL`, et Windows retire alors le fichier commencé. Ce qui est fini reste
   fini.

### 3.2 Déplacer sans rien perdre

- **Même volume** : un simple renommage (`MoveFileExW`), atomique et instantané, même
  pour un dossier de 10 000 fichiers.
- **Autre volume** (C: vers D:, clé USB) : Windows refuse le renommage
  (`ERROR_NOT_SAME_DEVICE`), on copie donc, puis on retire la source.

**Retirer la source**, c'est là que tout peut se perdre. `remove_dir_all(source)`
supprimerait ce qui s'y trouve **au moment du retrait**, y compris un fichier créé ou
modifié par un autre programme **pendant** une longue copie. On fait donc l'inverse :

1. chaque fichier copié est noté avec sa taille et sa date **d'avant la copie**
   (`Copied::files`) ;
2. à la fin, on ne retire que ces fichiers-là, et seulement si leur taille et leur date
   n'ont pas changé ;
3. puis les dossiers, du plus profond au moins profond, avec `remove_dir`, qui **échoue**
   sur un dossier non vide ;
4. s'il reste quelque chose, la source est gardée, et le bilan le dit (« 1 élément de la
   source gardé : modifié ou ajouté pendant la copie »).

Si la copie elle-même est incomplète (une jonction non suivie, un fichier illisible, une
annulation), on ne retire **rien** de la source.

**Vérifié pour de vrai**, sur deux volumes (le dossier temporaire sur C:, le dossier de
compilation sur D:). Le test `deplacer_vers_un_autre_volume` :

- vérifie que la copie a bien eu lieu (`via_copy`), ce qui prouve que la branche « autre
  volume » a tourné ;
- crée un fichier dans la source **pendant** la copie, depuis la routine de progression,
  et vérifie qu'il est toujours là, tandis que les fichiers copiés ont été retirés ;
- vérifie qu'une jonction dans la source fait garder la source.

Sur une machine à un seul volume, la deuxième moitié du test est sautée, avec un message.

### 3.3 Le renommage, sans course

Au jalon 10, `browse::rename` vérifiait que la cible n'existait pas, puis appelait
`std::fs::rename` (qui remplace). Entre les deux, un autre programme pouvait créer le
nom, qui aurait été écrasé. Le renommage passe maintenant par le même `MoveFileExW` sans
remplacement : c'est le système qui refuse. Le changement de casse seule
(`cours.pdf` → `Cours.pdf`) marche toujours (testé).

### 3.4 Ce qui n'est pas suivi

Les **jonctions et liens vers des dossiers** ne sont pas suivis dans une copie (copier
`C:\Users\moi` suivrait sinon `Application Data` à l'infini). Ils sont comptés et
signalés.

Copier un dossier **dans lui-même** est refusé ; copier un fichier dans son propre dossier
en fait une copie `x (2)`, comme l'Explorateur. Déplacer dans son propre dossier ne fait
rien, et le panneau le dit (« déjà dans ce dossier »).

### 3.5 La file des transferts (`crates/app/src/explorer.rs`)

Les transferts passent **un à la fois, dans l'ordre**, par un seul thread qui vide une
file (canal). Deux copies en même temps sur le même disque iraient moins vite qu'une
après l'autre. Une première version prenait un verrou commun à plusieurs threads :
l'ordre d'arrivée n'était alors pas garanti, d'où la file.

La progression est envoyée à la fenêtre au plus **dix fois par seconde** : une copie de
10 000 petits fichiers n'envoie pas 10 000 événements. Le bilan dit ce qui a échoué et
pourquoi, combien de liens ont été ignorés, et quels chemins ont été créés (l'interface
les sélectionne).

**Fermer l'application pendant une copie** : `Transfers::shutdown` annule tout, ferme la
file et attend au plus 5 secondes que la copie en cours s'arrête. Windows retire alors
le fichier commencé. Sans cette attente, le processus pourrait mourir au milieu de
`CopyFileExW` et laisser un fichier partiel. Testé : une copie de 64 Mo, fermée dès son
début, ne laisse rien de partiel.

---

## 4. Ouvrir à la bonne page (`core/src/launch.rs`)

Il n'y a pas de façon standard de dire « ouvre ce PDF à la page 12 » : chaque programme a
sa syntaxe. On lit donc le programme que Windows lancerait pour ce type de fichier
(`AssocQueryStringW`), puis on construit sa ligne de commande s'il est connu :

| Programme | Commande |
|---|---|
| Chrome, Edge, Brave, Vivaldi, Firefox | `file:///C:/…/cours.pdf#page=12` |
| SumatraPDF | `-page 12 cours.pdf` |
| Acrobat, Acrobat Reader | `/A page=12 cours.pdf` |
| VS Code (et Insiders, VSCodium) | `--goto notes.md:40` |
| Notepad++ | `-n40 notes.md` |
| Sublime Text | `notes.md:40` |

Sur ce portable, Windows associe les **PDF à Chrome** et les **`.md` à VS Code**, deux cas
gérés. Un programme inconnu, ou le Bloc-notes (qui n'a pas d'option de ligne) : ouverture
normale, comme avant. Si le programme associé ne démarre pas (désinstallé depuis), on
retombe aussi sur l'ouverture normale.

L'adresse `file:///` est encodée octet par octet (RFC 8089) : un `#` ou un accent dans
un nom (`Série #2.pdf` → `S%C3%A9rie%20%232.pdf`) ne se confond pas avec l'ancre
`#page=`.

La page ou la ligne vient de la recherche : c'est la première occurrence trouvée
(`Hit.location`, depuis le jalon 3). `HitView` porte maintenant `page` et `line` en plus
du texte « page 12 », et les deux fenêtres les passent à l'ouverture (Entrée). Les DOCX
(paragraphes) et PPTX (diapositives) s'ouvrent normalement : Word et PowerPoint n'ont pas
d'option fiable pour cela.

La fenêtre de recherche garde sa vérification : elle n'ouvre que des documents de l'index.

---

## 5. Les icônes de Windows (`core/src/icons.rs`, `core/src/png.rs`)

Les pastilles d'extension du jalon 10 sont remplacées par les **vraies icônes de
Windows**, et la colonne Type par le **nom de type de Windows**, dans sa langue
(« Document texte », « Dossier de fichiers », « Chrome PDF Document »).

**Une icône par extension.** `SHGetFileInfoW` avec `SHGFI_USEFILEATTRIBUTES` donne
l'icône d'un type d'après son seul nom (`fichier.pdf`), **sans lire le disque** : une
demande pour tous les PDF. Seuls les fichiers qui portent leur propre icône (`.exe`,
`.lnk`, `.ico`, `.url`, `.msi`…) sont demandés par chemin. L'interface ne demande que les
icônes des lignes visibles, groupées, et chaque clé une seule fois ; l'application garde
un cache (vidé au-delà de 4 000 clés).

**Des pixels au PNG** :

1. `GetIconInfo` donne deux bitmaps, les couleurs et le masque ;
2. `GetObjectW` donne leur taille (32 px, plus sur un écran à 150 % ou 200 %) ;
3. `GetDIBits` les lit en BGRA 32 bits, lignes de haut en bas ;
4. BGRA devient RVBA. Une icône ancienne n'a pas de canal alpha (tout à 0) : la
   transparence vient alors du masque ;
5. `png::encode_rgba`, **écrit de zéro**, produit le PNG : signature, bloc `IHDR`,
   pixels filtrés (filtre 0) et compressés en zlib (`flate2`, déjà utilisée pour les
   DOCX), bloc `IEND`. Chaque bloc porte un CRC-32, le même code que celui des segments
   de l'index.

Le PNG part en `data:image/png;base64,…`, seule source d'image permise par la CSP.
Affichée en 18 px, une icône de 32 px reste nette sur un écran à haute densité.

**COM.** `SHGetFileInfoW` exige COM sur le thread appelant. Une petite garde
(`ComScope`) l'initialise le temps de l'appel, et seulement s'il ne l'était pas déjà.

**Vérifié à l'œil.** Le test manuel `ecrire_icones` écrit quelques icônes en PNG dans un
dossier temporaire. Elles ont été ouvertes comme images : dossier jaune, icône PDF de
Chrome, transparence correcte. Ce sont des fichiers, pas une capture de ton écran.

---

## 6. Onglets, arbre, presse-papiers, glisser-déposer (interface)

### 6.1 Onglets

Chaque onglet garde son dossier, son historique précédent/suivant et l'élément sous le
curseur. Changer d'onglet relit son dossier (quelques millisecondes, jalon 10). Les
onglets ouverts sont gardés d'une ouverture à l'autre, par confort. Ctrl+E depuis la
fenêtre de recherche, ou `--explorer <dossier>`, réutilise un onglet déjà ouvert sur ce
dossier, sinon en ouvre un : les onglets ne s'empilent pas.

| Touche | Action |
|---|---|
| Ctrl+T | nouvel onglet sur le dossier affiché |
| Ctrl+W, clic du milieu sur l'onglet | fermer l'onglet |
| Ctrl+Tab, Ctrl+Maj+Tab | onglet suivant, précédent |
| clic du milieu sur un dossier (liste, arbre, emplacements) | l'ouvrir dans un onglet en arrière-plan |

### 6.2 Arbre des dossiers

Les lecteurs en sont les racines, avec leur place libre. Les sous-dossiers sont lus **à
la demande**, en dépliant (`explorer_subdirs`, sans les liens : l'arbre ne doit pas
boucler). L'arbre **se déplie seul jusqu'au dossier affiché**, suit Ctrl+H (fichiers
cachés) et se relit quand un dossier change sur le disque ou après un transfert.

L'arbre n'est pas virtuel, contrairement à la liste : au-delà de 500 sous-dossiers
(WinSxS en a 33 000), il n'en montre que 500 et renvoie à la liste pour les autres.

### 6.3 Presse-papiers

Ctrl+C copie, Ctrl+X coupe (les éléments coupés sont affichés pâles), Ctrl+V colle dans
le dossier affiché. Le menu contextuel ajoute « Coller dans ce dossier » sur un dossier,
et un menu sur le fond de la liste (Coller, Nouveau dossier, Actualiser). Couper puis
coller ne sert qu'une fois.

**Ce presse-papiers est interne à IndexFiles** : copier ici puis coller dans l'Explorateur
de Windows (ou l'inverse) ne marche pas. Le presse-papiers de Windows pour les fichiers
(`CF_HDROP`, OLE) demanderait beaucoup de FFI de plus ; c'est noté pour plus tard.
Ctrl+Maj+C (copier le chemin en texte) passe, lui, par le presse-papiers du système. Et
si du texte est sélectionné (dans l'aperçu), Ctrl+C copie ce texte.

### 6.4 Glisser-déposer

On peut glisser une ligne, ou toute la sélection, vers un dossier de la liste, un
élément du fil d'Ariane, un dossier de l'arbre, un emplacement ou un onglet. Les règles
sont celles de l'Explorateur : **Ctrl copie, Maj déplace ; sinon on déplace sur le même
lecteur et on copie vers un autre**. L'effet s'affiche pendant le survol.

Détails :

- **Appuyer sur une ligne** d'une sélection multiple ne la réduit pas tout de suite :
  c'est peut-être le début d'un glisser. Le clic, relâché sans glisser, la réduit.
- **Les chemins voyagent** dans un type MIME à nous. Un fichier glissé depuis une autre
  application n'a pas de chemin dans une page web : le dépôt est refusé.
- **Tauri a un gestionnaire de dépôt** à lui, qu'il faut couper sur la fenêtre de
  l'explorateur (`disable_drag_drop_handler`) pour que le glisser-déposer HTML fonctionne
  sous Windows.

### 6.5 Panneau des transferts

Au-dessus de la barre d'état : une barre de progression par transfert (octets copiés sur
le total), le fichier en cours et un bouton « Annuler ». À la fin, le bilan s'affiche. Un
succès sans histoire disparaît après 4 secondes, un problème reste affiché jusqu'à ce
qu'on le ferme. Le dossier de destination, s'il est affiché, est relu, ce qui vient
d'arriver sélectionné.

---

## 7. Code `unsafe` ajouté

Toujours dans `core/src/watch/win32.rs` seul, chaque bloc avec son commentaire `SAFETY` :

| Fonction | DLL | Ce qui la rend sûre |
|---|---|---|
| `TzSpecificLocalTimeToSystemTime`, `SystemTimeToFileTime` | kernel32 | structures `repr(C)` sur la pile ; fuseau nul = fuseau courant (documenté) |
| `CopyFileExW` | kernel32 | chemins verbatim terminés par un zéro ; le contexte de la routine de progression vit pendant tout l'appel (synchrone) et n'est lu que sur ce thread |
| `MoveFileExW` | kernel32 | chemins verbatim ; drapeaux 0 : ni remplacement, ni copie |
| `SHGetFileInfoW` | shell32 | structure de taille vérifiée ; l'icône rendue est toujours détruite |
| `CoInitializeEx`, `CoUninitialize` | ole32 | équilibrés par une garde, seulement si l'initialisation a réussi |
| `GetIconInfo`, `DestroyIcon` | user32 | les deux bitmaps rendues sont toujours supprimées |
| `GetDC`, `ReleaseDC` | user32 | le DC de l'écran, toujours rendu |
| `GetObjectW`, `GetDIBits`, `DeleteObject` | gdi32 | tampons de la taille exacte demandée (`largeur × hauteur × 4`), taille d'icône bornée à 256 px |
| `AssocQueryStringW` | shlwapi | tampon de 1 024 caractères, sa longueur passée et mise à jour |

La routine de progression de `CopyFileExW` est une fonction `extern "system"` écrite en
Rust. Windows l'appelle avec le pointeur `data` qu'on lui a passé, qui pointe sur un
contexte (le drapeau d'annulation et la fermeture de progression) vivant sur la pile de
l'appelant.

Tailles vérifiées à la compilation (64 bits) : `SHFILEINFOW` 696 octets, `ICONINFO` 32,
`BITMAP` 32 (et `SHFILEOPSTRUCTW` 56, depuis le jalon 10).

---

## 8. Ce qui n'est pas vérifié, et les limites

- **Rien de visuel n'a été vu** (l'écran était le tien). La fenêtre a été lancée
  invisible : le journal montre le listing, l'arbre déplié jusqu'au dossier, les icônes
  demandées et rendues, et les onglets restaurés. Restent à essayer :
  - le **glisser-déposer** dans WebView2 ;
  - les **raccourcis d'onglets**, Ctrl+Tab en particulier ;
  - le menu contextuel et le panneau des transferts ;
  - l'**ouverture à la bonne page dans Chrome** (`#page=`) et **à la bonne ligne dans
    VS Code** (`--goto`) : seule la ligne de commande est testée, rien n'a été lancé.
- **Presse-papiers interne** (section 6.3).
- **La colonne Type** affiche le nom de Windows, mais le tri « Type » se fait par
  extension : deux extensions de même nom de type ne sont pas regroupées.
- **Fermer la fenêtre pendant une copie** : la copie continue en arrière-plan (la file
  vit dans l'application), mais une fenêtre rouverte ne la voit plus et ne peut plus
  l'annuler. Quitter l'application, elle, l'arrête proprement (section 3.5).
- **Pas de miniatures** (aperçus d'images dans la liste) : elles demandent
  `IThumbnailCache`, de l'interface COM à la main.
- **Un fichier modifié pendant sa propre copie** (et pas avant ni après) : `CopyFileExW`
  copie ce qu'il lit. Comme la date a changé, la source n'est pas retirée dans un
  déplacement, mais la copie peut être un mélange de l'avant et de l'après.
- **Les dates des filtres hors Windows** sont en temps universel (pas de fuseau sans
  dépendance) ; l'outil vise Windows.

---

## 9. Tests ajoutés (269 au total, tous verts ; deux de plus lancés à la main)

| Test | Vérifie |
|---|---|
| `filter::separe_les_filtres_des_mots` | guillemets, familles, `-type:`, mots à deux-points |
| `filter::dates` | année, mois (février bissextile), jour, `<`, `<=`, `>`, `>=`, intervalles, dates refusées |
| `filter::relatif_et_correspondance` | `7j`, `2s`, extension en majuscules, exclusion |
| `filter::filtres_contre_un_operateur` | `AND`/`OR` orphelins, `(type:pdf)`, `NOT type:pdf` |
| `filter::jours_depuis_1970` | l'algorithme de date civile |
| `query::filtres_type_et_date` | de bout en bout : filtres seuls, avec `OR`, erreurs, pas de surlignage |
| `transfer::copier_sans_jamais_ecraser` | `rapport (2).pdf`, `TD (2)`, progression, source gardée |
| `transfer::deplacer_et_refus` | même volume, dans lui-même, destination absente |
| `transfer::annulation`, `annulation_d_une_copie` | rien de tronqué, fichier commencé retiré |
| `tests/browse.rs::deplacer_vers_un_autre_volume` | C: vers D: : copie, fichier ajouté pendant la copie gardé, jonction |
| `png::png_valide` | signature, CRC recalculé, `IEND`, pixels relus par zlib |
| `icons::cles`, `icons::icones_de_windows` | clés, icônes et noms de types réels, `.exe` |
| `icons::ecrire_icones` (`#[ignore]`) | PNG écrits pour être regardés |
| `launch::par_programme`, `adresses_file`, `association_de_windows` | lignes de commande, encodage RFC 8089, association réelle |
| `explorer::arbre_et_icones` | sous-dossiers triés, cache d'icônes |
| `explorer::transferts_en_file` | deux transferts dans l'ordre, jamais d'écrasement |
| `explorer::fermeture_pendant_une_copie` | arrêt à temps, aucun fichier partiel |

---

## 10. Comment tester

```powershell
cargo test --workspace
cargo test -p indexfiles-core ecrire_icones -- --ignored --nocapture   # icônes dans %TEMP%\indexfiles-icons

cd ui; npm run build; cd ..
$env:INDEXFILES_DATA_DIR = "$env:TEMP\indexfiles-essai"
cargo run -p indexfiles-app -- --explorer D:\Code\IndexFiles\tests\fixtures\corpus
```

À essayer, de préférence dans une **copie** d'un dossier de cours :

1. sélectionner trois fichiers, Ctrl+C, aller dans un autre dossier, Ctrl+V ; recommencer
   (les copies deviennent `x (2)`) ;
2. glisser un dossier vers un dossier de l'arbre sur **un autre lecteur** (copie), puis
   avec Maj (déplacement) ;
3. lancer une grosse copie et cliquer « Annuler » ;
4. Ctrl+T, Ctrl+Tab, Ctrl+W, clic du milieu sur un dossier ;
5. dans la fenêtre de recherche : `fourier type:pdf`, puis Entrée sur un résultat PDF
   (Chrome doit s'ouvrir à la bonne page) ; `modifié:7j` seul ;
6. dans l'explorateur, un dossier avec des `.exe` et des raccourcis (icônes propres).

---

## 11. Suite possible (jalon 12, sur demande)

1. **Plusieurs dossiers indexés** (changement du `MANIFEST`, nouvelle `VERSION`).
2. **Presse-papiers de Windows** pour les fichiers (`CF_HDROP`), et dépôt de fichiers
   venus de l'Explorateur de Windows.
3. **Miniatures** des images et des PDF (`IThumbnailCache`).
4. **Transferts visibles après réouverture** de la fenêtre, et tri par nom de type.
5. **Filtres de plus** : `taille:>10Mo`, `dans:Maths` (un dossier tapé dans la requête).
