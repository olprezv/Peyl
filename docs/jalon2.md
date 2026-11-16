# Jalon 2 : ce qui se passe, expliqué

Ce document explique le jalon 2 de bout en bout : ce que font les nouvelles commandes,
comment l'index est rangé sur le disque (avec un vrai fichier décortiqué octet par octet),
pourquoi chaque choix a été fait, et ce qui se passe si l'ordinateur plante au mauvais
moment. Le code correspondant est dans `crates/core/src/store/`.

> **Mise à jour du jalon 5.** Le format des **segments** décrit ici (sections 4.1 à 4.6,
> version 2 depuis le jalon 4) n'a pas changé. Le **`MANIFEST`** est passé en
> **version 2** : il liste *plusieurs* segments, avec pour chacun ses documents
> supprimés, plus la racine, l'option OCR et les fichiers illisibles. La version 1
> décrite en 4.7 est encore lue. Le dossier d'index contient aussi un fichier `LOCK`
> (le verrou de l'écrivain). Format détaillé, exemple réel et cycle d'écriture
> incrémental : [`jalon5.md`](jalon5.md), sections 3 et 5. Règle : un changement du
> format d'un segment change `VERSION` dans `store/segment.rs` ; un changement du
> manifeste change `VERSION` dans `store/manifest.rs`.

> **Mise à jour du jalon 18 (plusieurs dossiers indexés).** Le format des segments ne
> change toujours pas, mais le sens de leur « racine » (section 4.6) s'élargit : c'est
> le **dossier commun** aux documents du segment, écrit une fois, et non plus forcément
> le dossier indexé. Un segment dont les documents sont sur deux lecteurs écrit une
> racine vide et des chemins absolus ; un chemin qui ne se laisse pas rendre relatif
> exactement est écrit en entier. Les anciens segments (racine = dossier indexé) se
> lisent tels quels. Le **`MANIFEST`** passe en **version 3** : une *liste* de racines
> et des chemins d'échecs absolus ; la version 2 est encore lue et convertie
> ([`jalon5.md`](jalon5.md), section 3, et [`jalon18.md`](jalon18.md)).

> **Mise à jour du jalon 19.** Segments inchangés. Le **`MANIFEST`** passe en
> **version 4** : un `varint` de plus, juste après l'octet des options, la **version de
> l'extraction** (`extract::VERSION`). Un index produit par un autre code d'extraction
> (ou un manifeste v3, lu avec une extraction 0) est reconstruit d'un seul coup
> ([`jalon19.md`](jalon19.md), section 1).

---

## 1. En bref

Au jalon 1, l'index vivait en mémoire et était reconstruit à **chaque** recherche. Au
jalon 2, il est construit une fois, **enregistré sur le disque**, puis rechargé en
quelques millisecondes à chaque recherche.

```powershell
indexfiles index "C:\Cours"                      # construit et enregistre l'index
indexfiles search "fourier -discrète"            # recharge l'index et cherche
indexfiles stats                                 # décrit l'index enregistré
```

Par défaut, l'index est rangé dans `%LOCALAPPDATA%\IndexFiles\index`, dans ton profil
utilisateur : jamais dans les dossiers indexés. `--index-dir <dossier>` permet d'en
choisir un autre.

| Mesure (version release, sur ce laptop) | Résultat |
|---|---|
| Indexer ce dépôt (47 fichiers, 40 000 termes) | 0,7 s, 29 Mo de RAM, index de 1,4 Mo |
| Recharger cet index puis chercher | 7 ms de chargement, 0,15 ms de recherche |
| Indexer un `.log` de 40 Mo (6,3 millions de mots) | 3,5 s, 236 Mo de RAM, index de 13,9 Mo |
| Même fichier au jalon 1 | 16 s, ~700 Mo de RAM |
| Recharger l'index de 13,9 Mo | ~50 ms (vérification des CRC comprise) |

---

## 2. Ce qui se passe pendant `indexfiles index <dossier>`

```text
 dossier ──► parcours ──► extraction ──► analyse au fil de l'eau ──► index en mémoire
                                                                       │
                                                                       ▼
                       MANIFEST ◄── renommage ◄── seg_N.ixf ◄── encodage du segment
```

1. **Parcours** (`walk.rs`) : tous les fichiers du dossier, par ordre alphabétique, sauf
   les exclusions (`.git`, `node_modules`…).
2. **Extraction** (`extract/`) : le texte de chaque fichier, découpé en pages ou en
   lignes. On note aussi la **taille** et la **date de modification** du fichier :
   elles ne servent pas encore, mais le jalon 5 en aura besoin pour savoir si un
   fichier a changé.
3. **Analyse au fil de l'eau** (`index/memory.rs`). C'est le correctif du problème de
   mémoire du jalon 1 :
   - avant, on fabriquait la liste complète des mots du document (deux chaînes par
     mot), puis on la versait dans l'index ;
   - maintenant, chaque mot va directement dans l'index ;
   - un **cache par document** retient, pour chaque mot brut déjà vu, le terme qu'il
     donne. Dans un texte, la plupart des mots sont des répétitions : la
     racinisation, l'étape la plus chère, n'est faite qu'une fois par mot distinct.
     C'est ce qui fait passer le `.log` de 16 s à 3 s. (Jalon 7 : le cache est
     maintenant partagé par tous les documents du lot, voir `jalon7.md`, section 5.)
4. **Encodage du segment** (`store/segment.rs`) : l'index en mémoire est traduit en
   un fichier compact (section 4).
5. **Écriture sûre** (`store/mod.rs`) : segment, puis manifeste, puis ménage
   (section 5).

## 3. Ce qui se passe pendant `indexfiles search "<requête>"`

1. **Lire le `MANIFEST`** : il dit quel fichier segment est l'index courant.
2. **Lire le segment en entier** en mémoire, puis vérifier sa signature, sa version
   et le CRC de chaque section. Un fichier abîmé est refusé à cette étape.
3. **Décoder la table des documents**, et elle seule : chemins, langues, pages et
   lignes. Le reste (vocabulaire, postings) est décodé **à la demande**, uniquement
   pour les mots de la requête.
4. **Évaluer la requête** comme au jalon 1. Les requêtes passent par un trait Rust,
   `IndexRead`, et ne savent donc pas si l'index est en mémoire ou sur disque. Pour
   chaque mot, on cherche ses racines dans le vocabulaire et sa clé sans accents dans
   la table dédiée, puis on décode les listes de documents.
5. **Localiser chaque résultat** (page ou ligne de la première occurrence). On fait un
   seul passage sur les postings de chaque terme, en relevant au passage la première
   position des documents retenus. Avant, on refaisait un passage par couple (terme,
   résultat) : 5 000 résultats prenaient ~1 s, ils prennent maintenant ~1 ms.

La requête peut commencer par un tiret : `search "-brouillon"` est compris comme
« tout sauf brouillon », et non comme une option inconnue de la ligne de commande.

---

## 4. Le fichier octet par octet

### 4.1 L'exemple

Deux fichiers seulement, pour que tout tienne à l'écran :

| Fichier | Contenu | Positions des mots |
|---|---|---|
| `a.txt` | `Calcul de la dérivée` | calcul 0, de 1, la 2, dérivée 3 |
| `b.txt` | `Calcul intégral` | calcul 0, intégral 1 |

« de » et « la » sont des mots vides : ils prennent une position mais ne sont pas
indexés. Il reste 3 termes : `calcul`, `deriv` (racine de « dérivée ») et `integral`.

Le fichier obtenu fait **400 octets** :

```text
 en-tête     16 o    signature, version
 POSTINGS    15 o    les listes de documents et de positions
 TERMS       61 o    le vocabulaire
 UNACCENTED  59 o    les clés sans accents
 DOCS       157 o    la racine (110 o ici) + les 2 documents
 pied        92 o    où est chaque section, et ses CRC
```

### 4.2 L'en-tête (16 octets)

```text
49 58 46 53 45 47 0D 0A   "IXFSEG\r\n"  signature
01 00 00 00               version 1 (u32, octet de poids faible en premier)
00 00 00 00               réservé, doit valoir 0
```

> **Depuis le jalon 4, la version vaut 2** (`02 00 00 00`). Seul changement : l'octet
> « unité » des documents (section 4.6) peut aussi valoir 2 (paragraphe, DOCX) ou 3
> (diapositive, PPTX). Un index au format 1 est refusé avec un message qui demande de
> relancer `indexfiles index`. L'exemple ci-dessous date du jalon 2 et garde la
> version 1 ; le reste des octets est identique en version 2.

### 4.3 POSTINGS (15 octets) : qui contient quoi, et où

Les termes sont rangés dans l'ordre alphabétique. Chaque nombre est un **varint**
(section 6.1), et on stocke des **écarts** plutôt que des valeurs.

```text
calcul    04          la partie « documents » fait 4 octets
          00 01       doc 0 (écart 0 depuis le début), 1 occurrence
          01 01       doc 1 (écart 1 depuis le doc 0), 1 occurrence
          00          positions dans le doc 0 : 0
          00          positions dans le doc 1 : 0
deriv     02          partie « documents » : 2 octets
          00 01       doc 0, 1 occurrence
          03          position 3
integral  02
          01 01       doc 1, 1 occurrence
          01          position 1
```

Les documents et leurs fréquences d'un côté, les positions de l'autre : au jalon 3, le
classement BM25 n'aura besoin que des fréquences, et pourra sauter les positions sans
les décoder.

### 4.4 TERMS (61 octets) : le vocabulaire

C'est une **table de chaînes triées** (`store/strtable.rs`). Chaque entrée contient :
la longueur du début commun avec le mot précédent, la fin du mot, puis une charge
utile.

```text
00 06 63 61 6C 63 75 6C   commun 0, 6 octets : "calcul"
03 02 00 07               charge (3 o) : dans 2 docs, postings à l'octet 0, longueur 7
00 05 64 65 72 69 76      commun 0, 5 octets : "deriv"
03 01 07 04               dans 1 doc, postings à l'octet 7, longueur 4
00 08 69 6E 74 65 67 72 61 6C   "integral"
03 01 0B 04               dans 1 doc, postings à l'octet 11, longueur 4
00 00 00 00 00 00 00 00   le bloc n° 0 commence à l'octet 0
03 00 00 00 00 00 00 00   3 entrées
01 00 00 00 00 00 00 00   1 bloc
```

Ici aucun mot ne partage de début avec le précédent. Sur un vrai vocabulaire, ce cas
est fréquent : `transform`, `transformat`, `transformation`… ne stockent que leur fin.

Le **numéro d'ordre** d'un mot dans cette table (son *ordinal* : `calcul` = 0,
`deriv` = 1, `integral` = 2) lui sert d'identifiant sur le disque.

### 4.5 UNACCENTED (59 octets) : les clés sans accents

C'est la même structure. Elle associe chaque clé sans accents aux ordinaux des termes
qu'elle désigne :

```text
00 06 "calcul"   02 01 00    1 terme : l'ordinal 0 (calcul)
00 06 "derive"   02 01 01    1 terme : l'ordinal 1 (deriv)
00 08 "integral" 02 01 02    1 terme : l'ordinal 2
```

Voici comment `derivees`, tapé sans accent, retrouve `dérivée`. On retire les accents
de la requête, puis on la racinise : `derivees` → `derive`. Cette clé désigne
l'ordinal 1 (`deriv`), et les postings de `deriv` donnent `a.txt`, position 3, ligne 1.

### 4.6 DOCS (157 octets)

```text
00 6E …110 octets…        racine : UTF-8, 110 octets (le chemin complet du dossier)
02                        2 documents
00 05 61 2E 74 78 74      chemin relatif à la racine : "a.txt"
00                        langue : français
04                        4 tokens (calcul, de, la, dérivée)
01                        unité : ligne (0 page, 1 ligne ; depuis la version 2 :
                          2 paragraphe, 3 diapositive)
01 00                     1 ligne, qui commence à la position 0
17                        taille : 23 octets
B0 89 D4 FA C3 BE C8 F3 18   date de modification (ns depuis 1970)
00 05 62 2E 74 78 74      "b.txt"
00 02 01 01 00 11 …       français, 2 tokens, 1 ligne, taille 17, date…
```

Les chemins sont **relatifs à la racine** : celle-ci n'est écrite qu'une fois. Avant
cette optimisation, le même fichier faisait 622 octets au lieu de 400, chaque document
répétant les 110 octets de la racine.

### 4.7 Le pied (92 octets) et le MANIFEST (41 octets)

Le **pied** contient, pour chacune des 4 sections, sa position (u64), sa longueur (u64)
et son CRC-32 (u32). Suivent un CRC du pied lui-même et la signature `IXFEND\r\n`.
Le lecteur commence par lire les 92 derniers octets.

Le **MANIFEST** contient (version 1, celle des jalons 2 à 4) :

```text
"IXFMAN\r\n" · version 1 · génération 1 (u64) · 16 · "seg_00000001.ixf" · CRC-32
```

Depuis le jalon 5, le manifeste est en version 2 (plusieurs segments et leurs
suppressions) : voir [`jalon5.md`](jalon5.md), section 3.

---

## 5. Écriture sûre et crashs

### 5.1 L'ordre d'écriture

```text
1. seg_00000002.ixf.tmp   écrit, puis fsync (on attend qu'il soit vraiment sur le disque)
   → renommé en seg_00000002.ixf
2. MANIFEST.tmp           écrit, puis fsync
   → renommé PAR-DESSUS MANIFEST (remplacement d'un seul coup)
3. ménage                 seg_00000001.ixf et les .tmp sont supprimés
```

Le ménage ne touche **que les fichiers créés par l'index** : `seg_<chiffres>.ixf`,
`seg_<chiffres>.ixf.tmp` et `MANIFEST.tmp`, et jamais un dossier. `--index-dir` peut
désigner n'importe quel dossier : un `notes.tmp` à toi qui s'y trouverait n'est pas
effacé.

Le principe : **rien n'est jamais modifié sur place**. On écrit du neuf à côté, puis
un seul renommage fait basculer l'index. Sous Windows, avec Rust 1.99, `std::fs::rename`
appelle `MoveFileExW` avec le seul drapeau `MOVEFILE_REPLACE_EXISTING`, qui remplace le
fichier cible en une seule opération. Si cet appel échoue avec « accès refusé », `std`
réessaie avec `SetFileInformationByHandle` (`FileRenameInfoEx`, sémantique POSIX).
Vérifié dans le source de `std` (`library/std/src/sys/fs/windows.rs`, fonction
`rename`), consultable dans la doc locale installée par `rustup`.

### 5.2 Que se passe-t-il si l'ordinateur plante ?

| Moment du plantage | Ce qu'on trouve sur le disque | Résultat |
|---|---|---|
| Pendant l'écriture du segment | un `.tmp` à moitié écrit | l'ancien `MANIFEST` désigne l'ancien segment, intact : **ancien index** |
| Après le renommage du segment, avant le manifeste | un segment complet mais orphelin | personne ne le désigne : **ancien index** |
| Pendant l'écriture de `MANIFEST.tmp` | un manifeste temporaire à moitié écrit | l'ancien `MANIFEST` est intact : **ancien index** |
| Après le renommage du manifeste | le nouveau manifeste | **nouvel index**, complet (son segment a été forcé sur le disque avant) |

Dans tous les cas, on retrouve un index **complet et cohérent** : l'ancien ou le
nouveau, jamais un mélange. Les fichiers orphelins sont supprimés par l'indexation
suivante, qui choisit aussi un numéro de génération jamais utilisé.

**La lecture ne supprime jamais rien.** Elle pourrait sinon effacer le fichier qu'une
indexation est en train d'écrire.

### 5.2 bis Chercher pendant qu'on réindexe

Un test lance un thread qui réindexe 40 fois de suite pendant que l'autre ouvre l'index
et cherche en boucle. Sa première version a échoué environ une fois sur trois, et a
révélé deux cas réels :

1. **Le segment disparaît sous les pieds du lecteur.** La recherche lit le manifeste,
   qui désigne la génération 5. Entre-temps, l'indexeur publie la génération 6 et
   supprime le segment 5 pendant le ménage. Correctif : si le segment est introuvable,
   l'ouverture relit le manifeste, qui désigne maintenant la génération 6.
2. **« Accès refusé » sous Windows.** Un fichier en train d'être remplacé par un
   renommage, ou supprimé alors qu'un autre programme le tient ouvert, est inaccessible
   pendant quelques millisecondes. L'ouvrir renvoie `ERROR_ACCESS_DENIED`, au lieu de
   l'ancienne ou de la nouvelle version. Correctif : les lectures et les renommages
   réessaient brièvement, pendant une seconde au plus.

Le test a ensuite réussi 15 fois sur 15. Attention : il **dépend du timing**. Il
compte sur la fenêtre de nouvel essai d'environ 1 s ; sur une machine très chargée
(antivirus en pleine analyse, par exemple), un blocage plus long le ferait échouer
sans que le code soit faux. Ce cas préfigure le jalon 5, où l'indexeur
tournera en permanence pendant qu'on cherche.

Le test `crash_pendant_l_ecriture` reproduit ces situations : il laisse un segment
orphelin, un segment temporaire et un manifeste temporaire, puis vérifie que l'ancien
index reste lisible et que l'indexation suivante fait le ménage.

Ce qui n'est **pas** garanti, honnêtement :
- je n'ai pas fait de vraie coupure de courant, seulement des crashs simulés ;
- le code ne demande pas que le renommage soit écrit immédiatement sur le disque :
  `std::fs::rename` ne passe pas le drapeau `MOVEFILE_WRITE_THROUGH`. Après une
  coupure de courant, le renommage du manifeste peut donc être perdu, et on retrouve
  alors l'**ancien** index, toujours cohérent.

### 5.3 Fichier abîmé

Chaque section porte un **CRC-32**, une empreinte de 32 bits recalculée à l'ouverture.
Un seul bit changé modifie l'empreinte, et le fichier est refusé avec un message clair
au lieu d'être lu de travers. Les tests vérifient que :
- modifier **n'importe lequel** des octets du fichier est détecté ;
- un fichier tronqué, à **n'importe quelle** longueur, est détecté ;
- même si l'on modifie un octet **et** qu'on recalcule les CRC pour tromper la
  vérification, le programme ne plante jamais. Il renvoie une erreur ou des résultats
  faux, mais ne panique pas, parce que chaque lecture vérifie ses bornes.

---

## 6. Pourquoi ces choix

### 6.1 Varint + écarts

Un varint stocke 7 bits par octet : le 8e bit dit « il en reste ». Les petits nombres
prennent 1 octet, au lieu de 4 pour un `u32` :

```text
3 → 03        300 → AC 02        1 000 000 → C0 84 3D
```

Les listes sont triées, donc on stocke l'**écart** avec la valeur précédente. Les
documents 1000, 1003 et 1010 deviennent 1000, 3, 7. Les écarts sont petits, donc la
plupart tiennent sur 1 octet.

### 6.2 Vocabulaire trié, compressé par blocs

- **Trié** : on peut chercher un mot par dichotomie, et le jalon 3 pourra parcourir le
  vocabulaire dans l'ordre pour la tolérance aux fautes (automate de Levenshtein).
- **Début commun partagé** : les mots voisins dans l'ordre alphabétique se
  ressemblent, on ne stocke que leur fin.
- **Blocs de 16** : le premier mot de chaque bloc est stocké en entier, et la position
  de chaque bloc est notée dans un tableau. Chercher un mot coûte une dichotomie sur
  les blocs, puis au plus 16 mots lus. Sans blocs, il faudrait tout relire depuis le
  début pour reconstruire un mot.

### 6.3 Un seul fichier par segment

Le document d'architecture prévoyait quatre fichiers par segment (`.terms`, `.post`,
`.docs`, `.del`). J'en ai fait **un seul**, découpé en sections :
- un seul `fsync` et un seul renommage par segment ;
- impossible d'avoir un `.terms` d'une génération et un `.post` d'une autre ;
- le pied à la fin permet d'écrire les sections l'une après l'autre, sans connaître
  leurs tailles à l'avance.

### 6.4 Signatures terminées par `\r\n`

C'est la même astuce que le format PNG. Si un outil convertit les fins de ligne (Git
avec `autocrlf`, un transfert FTP en mode texte), la signature est abîmée et le
fichier refusé, au lieu d'être lu de travers.

### 6.5 Lecture complète plutôt que `mmap`

On aurait pu « projeter » le fichier en mémoire (`mmap`), pour que le système ne
charge que les pages lues. Sous Windows, un fichier projeté ne peut être **ni supprimé
ni remplacé** tant qu'il est ouvert. Une recherche en cours bloquerait alors le
remplacement de l'index par l'indexeur, ce qui gênera le jalon 5. On lit donc le
fichier en entier puis on le ferme : 14 Mo d'index occupent 14 Mo de RAM pendant une
recherche, ce qui reste raisonnable. On pourra mesurer l'alternative au jalon 7.
**Jalon 7** : seuls le vocabulaire et la table des documents restent en mémoire ; les
postings sont lus à la demande dans le fichier, ouvert en partage avec suppression (voir
`jalon7.md`, section 8).

### 6.6 Identifiant de terme = rang dans le vocabulaire trié

En mémoire, un terme reçoit son numéro dans l'ordre où il apparaît. Sur le disque, il
prend son rang alphabétique (son *ordinal*). La table des clés sans accents peut ainsi
désigner un terme par un simple petit nombre, sans répéter le mot.

---

## 7. Les tests ajoutés

| Test | Ce qu'il vérifie |
|---|---|
| `aller_retour_identique_a_la_memoire` | 15 requêtes donnent exactement les mêmes résultats et localisations sur disque qu'en mémoire ; métadonnées identiques ; la racine n'est écrite qu'une fois |
| `postings_identiques_terme_par_terme` | pour chaque terme : mêmes documents, même première position |
| `reindexer_remplace_et_fait_le_menage` | génération 2, ancien segment supprimé |
| `crash_pendant_l_ecriture` | orphelins ignorés à la lecture, supprimés à l'écriture suivante |
| `erreurs_claires` | pas d'index, segment disparu, manifeste abîmé |
| `chaque_octet_abime_est_detecte` | chaque octet modifié et chaque troncature sont refusés |
| `corruption_masquee_ne_fait_jamais_paniquer` | octet modifié + CRC recalculés : jamais de panique |
| `index_vide` | un index sans document s'enregistre et se relit |
| `recherche_pendant_une_reindexation` | 40 réindexations pendant des recherches en boucle : aucune ouverture n'échoue |
| `chemin_windows_non_utf8` | un nom de fichier Windows sans équivalent UTF-8 survit à l'aller-retour |
| unitaires `varint`, `crc32`, `strtable`, `manifest` | valeurs connues (`crc32("123456789") = CBF43926`), entrées invalides, plusieurs blocs, table vide |

Au total, **92 tests**, tous verts : `cargo test --workspace`.

---

## 8. Comment l'essayer

```powershell
cd D:\Code\IndexFiles
cargo build --release
.\target\release\indexfiles.exe index "C:\chemin\vers\tes\cours" -v
.\target\release\indexfiles.exe search "fourier OR laplace"
.\target\release\indexfiles.exe stats
```

Pour voir la sécurité en action : lance `index` sur un gros dossier, et pendant qu'il
tourne, lance `search` dans un autre terminal. La recherche lit l'ancien index tant que
le nouveau n'est pas complètement prêt.

---

## 9. Limites connues et suite

- **Toujours une reconstruction complète.** `index` refait tout l'index à chaque fois.
  La mise à jour fichier par fichier, avec un watcher, est le jalon 5. Le format y est
  prêt : taille et date sont déjà enregistrées, et le manifeste pourra lister
  plusieurs segments. *(Fait au jalon 5 : voir
  `jalon5.md`.)*
- **RAM pendant l'indexation.** L'index complet est construit en mémoire avant d'être
  écrit. Un fichier de 40 Mo demande 236 Mo de RAM. Sur 20 000 fichiers, il faudra
  probablement écrire un segment tous les N Mo puis les fusionner : à mesurer au
  jalon 7. *(Jalon 5 : un segment est validé tous les 64 Mo estimés, puis fusionné.)*
- **Les nombres gonflent le vocabulaire.** Dans le `.log`, `id=1`, `id=2`… donnent
  300 000 termes distincts. On pourrait limiter l'indexation des longs nombres ; je
  ne l'ai pas fait, car un numéro peut être exactement ce que tu cherches.
- **Un seul dossier indexé par `--index-dir`.** Réindexer un autre dossier dans le même
  dossier d'index remplace l'ancien ; la CLI affiche alors un avertissement. Pour
  garder les deux, utiliser deux `--index-dir`.
- **L'antivirus ralentit la première indexation.** Windows Defender analyse chaque
  fichier jamais ouvert : 5 000 petits fichiers ont pris 106 s la première fois,
  puis 1 s ensuite. Ce temps n'est pas celui du moteur.
- **Les chemins de plus de 260 caractères** ne sont toujours pas testés.

**Jalon 3** : le classement BM25 (les fréquences et longueurs sont déjà dans le
fichier), la phrase exacte (les positions aussi) et la tolérance aux fautes de frappe
(le vocabulaire trié se parcourt dans l'ordre avec `Table::for_each`).
