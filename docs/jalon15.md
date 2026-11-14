# Jalon 15 : vignettes plus rapides, et l'aperçu Office essayé puis écarté

Demande de l'auteur (2026-11-14) : « vas-y », en réponse aux trois pistes de
`docs/jalon14.md`, section 10. Je l'ai compris comme le feu vert pour les trois :

1. **un second thread de vignettes**, pour qu'un PDF lent ne retarde plus les autres ;
2. **un cache des vignettes sur le disque**, pour ne pas les refaire à chaque lancement ;
3. **l'aperçu complet des documents Office** par les modules d'aperçu de Windows.

Les deux premières sont faites. La troisième a été **essayée par une sonde puis écartée** :
les modules d'aperçu d'Office lancent Word et PowerPoint en entier, invisibles, et Word
n'a pas été refermé (section 4). Le code de la sonde n'a pas été gardé.

Aucune dépendance nouvelle, aucun appel réseau, format de l'index inchangé. Seuls
`crates/app/src/thumbs.rs` et l'interface changent ; `indexfiles-core` est intact.

## 1. Deux threads, une file à deux étages (`crates/app/src/thumbs.rs`)

Au jalon 14, un seul thread faisait toutes les images, et chaque demande de l'interface
envoyait ses fichiers **un par un**, en attendant chaque réponse. Ajouter un thread n'aurait
donc rien changé : il n'y avait jamais plus d'un travail en file. Trois changements vont
ensemble :

- **Une file partagée** (`Mutex<Queue>` + `Condvar`) au lieu d'un canal, lue par **deux
  threads** de basse priorité (`WORKERS = 2`, CPU et disque en arrière-plan comme
  l'indexation). Deux et pas plus : le laptop est modeste, et chaque vignette fait déjà
  travailler Windows (modules de vignettes, moteur PDF).
- **Deux étages** : les pages de PDF (l'aperçu en grand, que l'utilisateur regarde)
  passent toujours avant les vignettes de la grille.
- **Une demande est mise en file d'un coup** (`Thumbnails::run`) : tous ses fichiers
  entrent dans la file sous un seul verrou, chacun avec son rang ; les deux threads se les
  partagent, et les réponses sont remises dans l'ordre. Un PDF lent n'occupe plus qu'un
  thread ; l'autre continue.

La règle des générations du jalon 14 ne change pas : une vignette demandée pour un dossier
déjà quitté est sautée sans lire le disque. Nouveau : si un module de vignettes fait
paniquer le code Rust autour de lui, `catch_unwind` rend « pas d'image » au lieu de tuer le
thread (sans thread, plus aucune vignette jusqu'au redémarrage).

Côté interface, `ui/src/explorer/thumbs.ts` garde **deux lots en vol** au lieu d'un
(`LANES = 2`, lots de 4 au lieu de 6) : un lot qui attend un PDF lent ne retient plus le
suivant.

**Les tests le prouvent dans les deux sens.** Le travail est injecté (`Runner`) : de faux
travaux lents remplacent Windows.
- `un_travail_lent_ne_bloque_pas_les_autres` : une vignette rapide demandée pendant un
  travail de 1,5 s arrive en moins d'une seconde.
- `une_demande_se_partage_et_garde_l_ordre` : 4 travaux de 300 ms prennent moins d'une
  seconde et reviennent dans l'ordre.

Avec `WORKERS = 1`, ces deux tests **échouent** (essayé, puis remis à 2).

## 2. Le cache des vignettes sur le disque

**Pourquoi.** Windows garde ses propres vignettes (`thumbcache_*.db`), mais pas les pages
de PDF, que l'outil fait rendre par `Windows.Data.Pdf` (jalon 14) : chaque lancement les
refaisait. Mesure sur le vrai pont (application de debug cachée, `INDEXFILES_TRACE=1`) : la
vignette de `signal.pdf` prend **192 ms** au premier lancement et **2 ms** au suivant.

**Où.** `<données>/vignettes`, soit `%LOCALAPPDATA%\IndexFiles\vignettes`, ou le dossier de
`INDEXFILES_DATA_DIR` pendant les essais. C'est le dossier des réglages, pas celui de
l'index : le format de l'index et son `VERSION` ne sont pas touchés. La désinstallation
avec « supprimer les données » retire tout `%LOCALAPPDATA%\IndexFiles`
(`crates/app/installer-hooks.nsh`), donc ce cache aussi. Les tests passent leur propre
dossier à `Thumbnails::new` et n'écrivent jamais dans le vrai.

**Le format** : un fichier par image, nommé par une empreinte de la clé.

```
<empreinte FNV-1a 64 bits, 16 chiffres hexadécimaux>.vgn
"IFV1" | longueur de la clé (u32 LE) | clé (UTF-8)
       | largeur | hauteur | nombre de pages (u32 LE) | vraie vignette (u8) | PNG
```

- **La clé** est celle du cache en mémoire : `taille|page|longueur|date de
  modification|chemin`. Un fichier modifié change de clé et refait son image ; l'ancienne
  reste sur le disque jusqu'à son éviction.
- **Collision** : deux clés de même empreinte se partagent un nom. La clé complète est
  donc écrite dans le fichier et comparée à la lecture ; si elle diffère, c'est un échec de
  lecture, et l'entrée valide de l'autre clé est laissée en place.
- **Fichier abîmé** : en-tête, longueurs, UTF-8 de la clé et **les deux bouts du PNG**
  sont vérifiés (la signature `\x89PNG` au début, le bloc `IEND` et son CRC à la fin). Un
  fichier tronqué perd forcément sa fin ; il est retiré et l'image refaite. Jamais de
  panique : toutes les lectures passent par `get(..)`.
- **Écriture atomique** : fichier temporaire numéroté (deux threads peuvent écrire), puis
  renommage. Une coupure ne laisse jamais une image à moitié écrite sous le vrai nom.

**Ce qui y va** : les vraies vignettes et les pages de PDF seulement. Pas les icônes : elles
se refont vite, et c'est ce qu'ont les fichiers dans le nuage, qu'on ne lit jamais. Pas les
demandes sautées.

**Les tailles.** L'aperçu en grand demande ses pages à la hauteur de la fenêtre, donc à des
tailles toujours différentes. Elles sont maintenant arrondies au pas de 200 px au-dessus
(`page_size` : 601 → 800). Sans cela, chaque taille de fenêtre aurait rempli le cache de
quasi-doublons. Les petites pages (bandeau de l'aperçu, 120 px) gardent leur taille.

**Le budget : 256 Mo**, avec éviction des moins récemment utilisées. La date de
modification de chaque fichier sert d'« usage » : une image relue alors qu'elle a plus de
24 h est « touchée » (date remise à maintenant). On ne la touche pas à chaque lecture, ce
qui ferait une écriture disque par vignette affichée. Le total est compté une fois (un
parcours du dossier à la première écriture), puis tenu à jour. Au-delà du budget, on retire
les plus anciennes jusqu'à 80 % du budget, pour ne pas évincer à chaque nouvelle image. Une
image de plus de 16 Mo n'est pas gardée.

**Vie privée.** Ces images montrent le contenu de tes fichiers, comme le cache de Windows.
Elles restent sur ton disque, sous ton profil. Celles de fichiers supprimés restent jusqu'à
leur éviction. Les réglages indiquent maintenant la taille du cache (« 412 vignettes
gardées sur le disque (23 Mo sur 256) ») et ont un bouton **Vider**. Commandes :
`thumbs_cache_info`, `thumbs_cache_clear` (le cache en mémoire est vidé avec).

**Tests** : `disque_aller_retour_et_fichiers_abimes` (aller-retour, collision simulée,
fichier tronqué à 0, 3, 6, 20 octets et dans le PNG, longueur absurde, vidage),
`disque_borne` (budget réduit à 10 Ko : la plus récente reste, la plus ancienne part),
`tailles_de_page_arrondies`. `vignette_et_page_de_pdf` vérifie aussi qu'un second service
relit la vignette et la page depuis le disque.

## 3. Ce que l'interface montre de neuf

Rien de visible dans l'explorateur : les vignettes arrivent plus vite, surtout à la
réouverture d'un dossier de PDF. Dans les réglages, sous « Vignettes pour tous les
fichiers » : la taille du cache et le bouton « Vider ». Le faux pont des rendus hors écran
(`tools/apercu-ui/mock.js`) connaît les deux commandes nouvelles.

## 4. L'aperçu Office : essayé, puis écarté

**Le principe.** Le volet de visualisation de l'Explorateur montre un document Word ou une
présentation PowerPoint en entier, grâce aux **modules d'aperçu** (`IPreviewHandler`)
installés par chaque logiciel. Un module dessine dans une **fenêtre native**, pas dans une
page web. Il aurait donc fallu poser une fenêtre enfant par-dessus la WebView, à
l'emplacement de l'aperçu, et y faire dessiner le module.

**La sonde** (FFI dans `win32.rs`, test ignoré, dans une fenêtre cachée) :

```
AssocQueryStringW(ASSOCSTR_SHELLEXTENSION, ".docx", IID_IPreviewHandler) → CLSID
CoCreateInstance(CLSID, CLSCTX_LOCAL_SERVER)        → IPreviewHandler, hors processus
IInitializeWithStream (sinon IInitializeWithFile)   → le fichier
SetWindow(fenêtre STATIC enfant, rectangle), DoPreview, SetRect, Unload
```

**Ce qu'elle a trouvé sur ce portable :**

| Type    | Module trouvé                         | Résultat                                          |
|---------|---------------------------------------|---------------------------------------------------|
| `.docx` | Microsoft Word previewer              | refusé, par le flux comme par le chemin (`0x80004005`) |
| `.pptx` | Microsoft PowerPoint previewer        | ouvert en 2,2 s, hors processus, fermé proprement |
| `.xlsx` | Microsoft Excel previewer             | non essayé (pas de fixture)                       |
| `.txt`, `.ttf` | modules de Windows              | non essayés                                       |
| `.pdf`, `.md`, `.mp4`, `.zip` | aucun                    | —                                                 |

**Pourquoi c'est écarté.** Les modules d'Office ne dessinent pas eux-mêmes : ils lancent
**Word ou PowerPoint en entier**, sans fenêtre.
- Après le premier essai, **`WINWORD.EXE` (186 Mo) était encore là plus de 90 s après**,
  alors que l'aperçu avait échoué et que toutes les références avaient été rendues.
- Au second essai, `POWERPNT.EXE` est apparu à son tour et s'est fermé seul peu après.
- J'ai arrêté moi-même le Word lancé par la sonde. Aucun document à toi n'y était ouvert :
  il avait démarré pendant la sonde, sans fenêtre.

Cela heurte deux contraintes du projet : rester **léger en RAM** (un Word invisible de
près de 200 Mo, à chaque document regardé), et ne rien lancer qu'on ne contrôle pas
(Office a ses propres connexions : licence, mises à jour, télémétrie). S'y ajoutent les
difficultés qui restaient à régler :
- la fenêtre native prend le clavier (Échap et les flèches de l'aperçu ne répondraient
  plus) ;
- elle passe par-dessus tout ce que la page dessine à cet endroit ;
- le résultat est invérifiable sans voir l'écran.

La règle fixée avant la sonde était : « s'il bloque ou laisse un processus derrière lui,
on l'écarte ». Elle s'est appliquée.

**Ce qui reste possible** (non fait, à décider) :
- garder l'aperçu natif pour les modules **de Windows** seulement (texte, polices, RTF,
  courriels), qui ne lancent pas de gros logiciel ;
- ou proposer l'aperçu Office en option **désactivée par défaut**, avec un avertissement
  clair (« lance Word en arrière-plan »), en refermant le serveur après l'aperçu.

Pour l'instant, un document Office montre, comme au jalon 14, sa vignette de Windows (la
première page ou diapositive) et le début de son texte extrait.

## 5. Comment c'est vérifié

- **Tests** : 281 verts (`cargo test --workspace`), 3 ignorés (sondes manuelles), clippy
  sans avertissement. Nouveaux : les cinq tests des sections 1 et 2.
- **Vrai pont** (application de debug, `--hidden --explorer <dossier>`,
  `INDEXFILES_DATA_DIR` temporaire, `INDEXFILES_TRACE=1`, deux lancements de suite) :

  ```
  tests\fixtures\corpus\cours, 1er lancement : explorer_thumbnails … 1 image(s), 192 ms
  tests\fixtures\corpus\cours, 2e lancement  : explorer_thumbnails … 1 image(s), 2 ms
  tests\fixtures\office,       1er lancement : 2 image(s), 475 ms (1 seule écrite : l'autre est une icône)
  tests\fixtures\office,       2e lancement  : 2 image(s), 425 ms (l'icône est refaite)
  ```
- **Rien n'a été vu dans la vraie fenêtre**, comme aux jalons précédents.

## 6. Comment tester

1. Installer avec le nouvel installeur
   (`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`, `docs/jalon12.md`,
   section 5).
2. Ouvrir un dossier de cours plein de PDF en grandes vignettes, attendre qu'elles
   arrivent, fermer l'explorateur (ou quitter l'application), rouvrir le même dossier : les
   vignettes doivent apparaître presque tout de suite.
3. Dans un dossier qui mélange un très gros PDF et des images : les images ne doivent plus
   attendre le PDF.
4. Réglages : la ligne « N vignettes gardées sur le disque (… Mo sur 256) », puis
   « Vider » : elle passe à « Aucune vignette gardée sur le disque. ».
5. Le dossier `%LOCALAPPDATA%\IndexFiles\vignettes` contient des fichiers `.vgn` ; on peut le
   supprimer à la main sans rien casser.

## 7. Ce qui n'a pas été fait (et la suite proposée)

- **L'aperçu Office** (section 4) : écarté pour ce jalon ; deux variantes restent possibles
  sur décision.
- **Un aperçu complet des vidéos et des sons** (lecture dans l'aperçu en grand) : la
  WebView sait lire certains formats (`<video>`), mais il faudrait servir le fichier à la
  page sans serveur local. Piste à étudier.
- **Nettoyage du cache par fichier** : les images de fichiers supprimés ou modifiés restent
  jusqu'à leur éviction. On pourrait les retirer quand l'explorateur met un fichier à la
  Corbeille.
- Pistes toujours ouvertes : `docs/jalon11.md`, section 11 (plusieurs dossiers indexés,
  presse-papiers de Windows, transferts visibles après réouverture, filtres `taille:` et
  `dans:`) et `docs/jalon12.md`, section 8 (emplacement de l'index, taille de la fenêtre
  retenue, numéro de version).
