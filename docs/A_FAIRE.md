# À faire à la reprise (état au 2026-12-10)

**Revue de tout le code (2026-12-10)**, PR #1 de `olprezv/Peyl` fusionnée : aucune
faille grave ; 10 corrections (requête trop imbriquée qui faisait tomber l'application,
extraits perdus en tapant vite, dossier d'index indexé selon la casse, surveillance d'un
dossier recréé, favoris enregistrés en parallèle, débordements, Corbeille, `no-store`,
adresses web). Installeur reconstruit depuis `main` (`8801699`), **pas encore installé**
par l'auteur (celui du jalon 25 l'est, « c'est bon »).

**Prochaine étape : la recherche** (priorité de l'auteur). À lui redemander : feu vert
(noms sur tous les lecteurs, OCR proposé, classement) et 3 ou 4 recherches ratées
(requête + fichier attendu).

**Jalon 25 terminé (2026-12-06)** (`docs/jalon25.md`) : c'était le « design à reprendre
en partie » du 2026-11-20. L'explorateur s'ouvre sur l'accueil seul (réglage « Rouvrir
les onglets de la dernière fois », désactivé par défaut) ; favoris en tête de la colonne
de gauche (maquette A, https://claude.ai/artifact/A1x8GFezTGwxLsFWrYjtzw), étoile du
titre, Ctrl+1 à 9, rangés par glisser, `<données>\favoris.json`. Vu seulement hors
écran : à essayer (`docs/jalon25.md`, section 5). Pas encore d'installeur reconstruit.
Le dossier vide `D:\Code\IndexFiles` (restes `target` et `ui`, 0 Go) peut être
supprimé par l'auteur.

**Jalon 24 terminé (2026-12-03)** (`docs/jalon24.md`) : l'application s'appelle
**Peyl**, logo « Feuillets, Nuit » (planches :
https://claude.ai/artifact/62YbY4xdgzqBcHf4NWETkx). Installeur
`target\release\bundle\nsis\Peyl_0.1.0_x64-setup.exe` construit, **jamais lancé** :
il désinstalle l'IndexFiles installé (données gardées). À vérifier au premier
lancement : `docs/jalon24.md`, section 6. Norl : PR #116 (`peyl`) fusionnée. Aussi à voir après réinstallation : les dates des
Téléchargements (ci-dessous).

**Page GitHub refaite (2026-12-06)**, dans le style de Norl-versions (demandé le
2026-12-03, le style seulement, pas les releases) : `README.md` (bandeau, bouton
« Installer » vers la section, badges, quatre raisons, images, sections repliables,
« Sous le capot », questions, English). Images dans `docs/readme/`, refaites par
`tools/readme/fabriquer.sh` (rendus hors écran, données inventées, après
`npm run build`). Poussée. Dépôt renommé le 2026-12-06 : `olprezv/Peyl` (privé : la page n'est visible
que de l'auteur tant qu'il ne le rend pas public) et `D:\Code\Peyl` en local.

- Téléchargements (`D:\Basics`, déplacé le 2026-11-12) : **fait le 2026-12-03** (accord
  de l'auteur) : `settleArrivals` (`ui/src/explorer/groups.ts`) prend la date de
  modification des fichiers créés en bloc (20 ou plus dans la même minute) et modifiés
  avant leur création. Sur `D:\Basics` : 495 fichiers sur 544 retrouvent leur date.
  Reste : la bulle « Arrivé : » de la liste non regroupée garde la date brute.

**Jalon 23 terminé (2026-12-03)** (`docs/jalon23.md`, branche `jalon23`, poussée) :
CI GitHub (Linux à chaque envoi, Windows à la main ou le lundi) ; allers-retours de
l'index tirés au hasard (splitmix64) ; documents abîmés jamais en panique ; catalogue
des noms compact en mémoire (+65,6 Mo → +11,2 Mo sur `D:\`) ; « Par date » en
vignettes et selon la modification ; doublons au contenu identique sur la carte
Téléchargements. Jalon 22 validé par l'auteur après réinstallation (« les vues me
vont »). À voir dans la vraie application : `docs/jalon23.md`, section 10.
Toujours en attente : 3 ou 4 recherches ratées (voir plus bas), design à reprendre en
partie. `PISTES.md`, `PISTES-ECOSYSTEME.md` et `docs/marche-2026-11-22.md` restent non
suivis par git (l'auteur n'a pas dit quoi en faire).


**Jalon 21, partie catalogue, terminé (2026-11-30)** (`docs/jalon21.md`, branche `jalon21`
fusionnée dans `main`, rien de poussé) : à la demande de Norl-Launc
(`D:\Code\Norl-Launc\docs\demande-indexfiles-catalogue.md`), l'application écrit son
catalogue des noms dans `noms.ixn` (dossier d'index), et `store::catalog::CatalogFile`
le lit sous une forme compacte, avec les mêmes résultats que `Catalog::search`. Mesures
sur `D:\` (racine réelle depuis `settings.json`) : 228 150 entrées, 10,7 Mo, écriture
en 131 à 158 ms, lecteur ouvert en 8,5 ms (+10 Mo), recherche en 5 à 14 ms. Conseil à
Norl-Launc : ouvrir à la première recherche et relâcher après inactivité (section 6).
Installeur reconstruit (`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`), jamais lancé.

Jalon 16 **terminé et commité** (`docs/jalon16.md`) :
- **performance** de l'explorateur, mesurée sur Téléchargements (`D:\Basics`, 515 fichiers) :
  vignettes demandées seulement quand le défilement se calme, un seul PDF rendu à la fois,
  images servies par les protocoles `ifimg`/`ifmedia` au lieu de base64 ; CPU d'un
  défilement complet : CPU −80 %, 44 vignettes au lieu de 515, mémoire privée −50 % ;
- **vue compacte** sans aperçu (4e bouton de la barre) ;
- **aperçu Office maison** (DOCX, PPTX, XLSX lus par IndexFiles, sans Office) ; **vidéos et
  sons** dans l'aperçu en grand ; vignettes oubliées à la Corbeille ;
- **lien avec Norl** : « Téléchargé depuis … · Ouvrir la page dans Norl » (flux
  `Zone.Identifier`), « Ouvrir dans Norl » (`.html`, `.url`), `indexfiles-app --search`.

300 tests verts. Installeur reconstruit
(`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`). Rien n'est en cours.

**Norl** (`D:\Code\Norl`, le navigateur de l'auteur) : commit sur la branche **locale**
`indexfiles` (téléchargements ouverts dans IndexFiles, mot-clé `!f` dans la palette,
réglage « Ouvrir avec IndexFiles ») ; 1784 tests et typecheck verts. **Ni poussée ni
fusionnée** : chez Norl, fusionner publie une version chez ses amis.

Jalons 14-15 (avant) : escalier d'intercalaires, grille de vignettes, aperçu en grand,
accueil éditable (maquettes : https://claude.ai/artifact/CPY4wTjis1Y771AXtRXgLo) ; deux
threads et cache disque des vignettes ; aperçu par les modules d'Office écarté.

Apparence vérifiée uniquement par des rendus hors écran (`tools/apercu-ui/rendre.sh`) :
**rien n'a été vu dans la vraie fenêtre de l'application**.

## Prochaine session
- **Pistes notées le 2026-11-20** (catalogue des noms compact pour le jalon 21 : **fait** le
  2026-11-30 ; contrôles de qualité : à faire) : lire `PISTES.md` à la racine. Vue
  d'ensemble : `PISTES-ECOSYSTEME.md` (à la racine du projet).
- Piste mémoire (`docs/jalon21.md`, section 9) : l'application pourrait chercher dans la
  forme compacte au lieu de son `Catalog` en mémoire : **faite** au jalon 23 (+65,6 Mo
  pour `D:\` → +11,2 Mo).
- **Design à reprendre en partie** : **fait au jalon 25** (ouverture sur l'accueil, favoris). Note d'origine (auteur, 2026-11-20 : « on va devoir reprendre en
  partie le design »). Revient sur la validation du 2026-11-14. Parties concernées : à
  demander à l'auteur. Méthode : questions puis maquettes avant de coder (comme au
  jalon 14, maquettes : https://claude.ai/artifact/CPY4wTjis1Y771AXtRXgLo).
- « Faudra ajouter les dossiers » (2026-11-16) : **passé** par l'auteur le 2026-11-19.
- **En attente de l'auteur (2026-11-19)** : feu vert pour un jalon 21 « recherche »
  (nom sur tous les lecteurs, OCR proposé si scans, vérif du classement) et 3 ou 4
  recherches ratées (requête tapée + fichier attendu). Lui redemander à la reprise.
- **En premier : améliorer nettement la recherche** (auteur, 2026-11-16 : « dans la recherche ça
  ne trouve quasiment rien de ce qui existe »). Constat du même jour, en lecture seule sur
  l'index réel :
  - un seul dossier indexé, `D:\Cours` (`settings.json`), 105 documents,
    5 687 termes, OCR désactivé, 2 fichiers illisibles ;
  - ces 105 documents sont cohérents avec le dossier : hors `node_modules`, `.git`, etc.
    (exclusions par défaut), il ne contient qu'une centaine de fichiers lisibles ;
  - donc tout ce qui est ailleurs (Documents, Téléchargements, autres lecteurs) est
    introuvable, par le contenu **et par le nom** (le catalogue des noms ne couvre que les
    dossiers indexés).
  - Pistes à proposer : ajouter les dossiers (lien avec la note ci-dessus) ; recherche par
    nom sur tous les lecteurs, indépendante de l'index du contenu ; OCR proposé quand des
    scans sont présents ; demander à l'auteur 3 ou 4 recherches qui ont échoué, pour
    vérifier qu'il ne s'agit pas aussi d'un défaut du classement ou de l'analyse.
- **Jalon 18 terminé (2026-11-15)** (`docs/jalon18.md`) : plusieurs dossiers indexés
  (MANIFEST v3) et emplacement de l'index ; Corbeille dans l'explorateur ; presse-papiers
  de Windows ; filtres `taille:` et `dans:` ; fenêtre de l'explorateur retenue
  (`<données>\fenetre.json`, section 8, jamais vue à l'écran). Installeur du jalon 18 reconstruit.
- **Attention** : le nouvel index (v3) n'est plus lisible par l'application installée du
  jalon 17 : réinstaller avant de lancer le nouveau CLI sur l'index réel.
- **Jalon 17 terminé (2026-11-14)** : `docs/jalon17.md`. Recherche par nom partout
  (catalogue en mémoire, fenêtre de recherche comprise ; clavier rendu à la barre après un
  clic) ; bouton Corbeille sur l'accueil ; vitesse d'ouverture : une image pour tous les
  dossiers ordinaires et icônes gardées sur le disque (Téléchargements, premier écran :
  176 → 29 ms après relance, 570 → 430 ms à froid, mesuré sur ce portable ; dessin dans la vraie fenêtre non vu).
  Installeur reconstruit. Rien n'est en cours.
- **Mesures** : le profil WebView2 (vue, onglets dans `localStorage`) est celui de
  l'application installée, même avec `INDEXFILES_DATA_DIR` ; `mesure-explorateur.ps1`
  impose la vue (`-Vue`). Faire fermer l'application installée avant de mesurer.
- Avis de l'auteur sur le jalon 16 : « bien plus rapide » ; Norl marche (un bogue de
  clavier de la fenêtre de recherche, corrigé au jalon 17). **Validés le 2026-11-14** :
  l'accueil en cartes par matière, l'ambiance « atelier » et l'apparence en général
  (« en soi ça me va »).
- Suite possible (sur demande seulement) : `docs/jalon16.md`, section 9 ; mesure par
  l'auteur si l'ouverture reste lente à l'écran (`docs/jalon17.md`, section 4.6).

## À faire par l'auteur
- **Réinstaller l'application avec l'installeur du jalon 21** (reconstruit le 2026-11-30) :
  elle écrit alors `noms.ixn`, que Norl-Launc lira à son jalon 4. Depuis l'installeur du
  jalon 20, l'index n'est **pas** reconstruit : segments, `MANIFEST` et `extract::VERSION`
  sont inchangés. Vérifier ensuite que `noms.ixn` apparaît dans le dossier d'index
  (`docs/jalon21.md`, section 10). Puis suivre `docs/jalon20.md`, section 5, `docs/jalon19.md`, section 8 (aperçu PowerPoint et Excel,
  fautes, texte des images avec l'OCR), puis `docs/jalon17.md`, section 6, et `docs/jalon18.md`,
  section 8 (fenêtre retenue). Installeur : `target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`, à
  installer dans `D:\App\IndexFiles`.
- **Deux onglets ajoutés par mes essais** (`D:\Basics`, `target\bench\gros`) dans
  l'explorateur installé : les fermer s'ils reviennent (`docs/jalon17.md`, section 4.1).
- **Dire si Téléchargements s'ouvre encore lentement à l'écran** : tout a été mesuré
  fenêtre cachée ; le dessin dans la vraie fenêtre n'a pas été vu (`docs/jalon17.md`,
  sections 4.6 et 6, étapes 7 et 8).
- **Norl** : essayer la branche `indexfiles` avec `npm run dev` dans `D:\Code\Norl`, puis
  décider de la PR (la fusionner la publie).
- **Essayer l'explorateur** (rien de visuel n'a pu être vu) : `docs/jalon11.md`,
  sections 8 et 10 (glisser-déposer, onglets, Ctrl+Tab, panneau des transferts, Chrome à la
  bonne page, VS Code à la bonne ligne), puis `docs/jalon10.md`, sections 13 et 15. Zone de notification → « Explorateur », Ctrl+E dans la fenêtre de recherche, ou
  `indexfiles-app --explorer <dossier>`. À regarder : liste virtuelle, menu contextuel,
  renommage (F2), confirmation de la Corbeille (Suppr), « Copier le chemin » (Ctrl+Maj+C,
  non essayé dans WebView2).
- **Deux fichiers de test sont dans ta Corbeille** (`indexfiles-test-corbeille-a.txt`,
  `indexfiles-test-corbeille b.txt`), déposés par le test `corbeille_vraie` : à vider.
- **Essayer la fenêtre** (rien de visuel n'a pu être vérifié, l'écran était utilisé) :
  `docs/jalon6.md`, section 15. D'abord avec `INDEXFILES_DATA_DIR` vers un dossier
  temporaire, puis sur tes vrais cours.
- ~~Décider pour WebView2~~ : **décidé le 2026-12-09** (accepté, signalé dans le README ; pare-feu en option) (`docs/jalon6.md`, sections 9.3 et 13) : le runtime de
  Microsoft ouvre une connexion vers `52.96.x.x:443` que les arguments de Chromium ne
  coupent pas. Il occupe aussi 329 Mo de mémoire (jalon 7, section 8.3).
- **Antivirus** (jalon 7, section 3) : la première lecture de chaque fichier est freinée
  par l'antivirus installé (24 min pour 66 000 fichiers HTML). Rien n'a été changé dans
  ses réglages ; une exclusion du dossier indexé serait un choix de sécurité à faire
  soi-même.
- Ouvrir depuis l'application un fichier au chemin de plus de 260 caractères (non vérifié :
  `explorer.exe` a ses propres limites).

## Questions réglées
- Jalon 16 : aperçu Office par lecture maison du ZIP/XML (pas d'Office lancé, pas de
  `v-html`) ; images par protocoles internes (`ifimg`, `ifmedia`) au lieu de base64 ; lien
  avec Norl par arguments de lancement seulement (aucun serveur local, aucun port) ; Norl
  modifié sur une branche locale, jamais poussée sans demande.
- Jalon 15 : « vas-y » compris comme les trois pistes du jalon 14 ; deux threads (pas
  plus : laptop modeste) ; cache disque dans le dossier de données, pas dans l'index ;
  aperçu Office écarté (processus Office laissés derrière lui).
- Jalon 14 : direction choisie sur maquettes (escalier d'intercalaires + grille de
  vignettes) ; vignettes et PDF demandés à Windows, sans dépendance ; fichiers dans le nuage
  jamais lus ; accueil dans `home.json`, à part des réglages ; format de l'index inchangé.
- Jalon 13 : refonte visuelle seulement (pas de nouvelle fonction), logique de
  l'explorateur gardée ; index rétrogradé, pas retiré ; polices de Windows seulement.
- Jalon 11 : copier/coller, bonne page, filtres, onglets et arbre, icônes ; pas plusieurs
  dossiers indexés. Programmes de « bonne page » détectés seuls (PDF : Chrome, `.md` : VS
  Code sur ce portable). Conflits : jamais d'écrasement, `x (2)`. Format inchangé.
- Jalon 10 : opérations sûres seulement (renommer, nouveau dossier, Corbeille ; pas de
  copier/coller) ; tous les lecteurs ; deuxième fenêtre. Format sur disque inchangé.
- OCR désactivé par défaut : gardé. Watcher : FFI `kernel32` à la main.
- Jalon 6 : extraits par relecture du fichier ; Tesseract non embarqué ; lancement au
  démarrage en option, désactivé par défaut.
- Jalon 7 : pas de profileur ni de dépendance nouvelle ; threads d'extraction = un quart
  des cœurs (1 à 4), 1 avec l'OCR ; format sur disque inchangé.
- Jalon 8 : vérification du CRC gardée complète à l'ouverture (pas de report en
  arrière-plan) ; analyse dans les threads d'extraction, résultats toujours remis dans
  l'ordre ; format sur disque inchangé.
- Jalon 9 : 64 fichiers en cours par thread (une interruption ne lit plus la file) ; essais
  sans gain retirés (longue file des tâches) ; format sur disque inchangé.

## Suite possible (sur demande)
- Après le jalon 12 : numéro de version (emplacement de l'index et fenêtre retenue :
  faits au jalon 18) (`docs/jalon12.md`, section 8).
- Jalon 13 possible : `docs/jalon11.md`, section 11 (plusieurs dossiers indexés,
  presse-papiers de Windows, miniatures, transferts visibles après réouverture, filtres
  `taille:` et `dans:`).
- Pistes de performance restantes : `docs/jalon9.md`, section 8 (analyse hors découpage,
  extraction des PDF, taille/date sur le thread appelant, phrases à mots fréquents).
- **Refaire les mesures sur une machine au repos** : les jalons 8 et 9 ont été mesurés sur
  un portable très chargé ; à 1 thread, le gain du jalon 9 n'a pas pu être établi.
- Mesurer l'indexation de la doc Rust (arrêtée faute de mémoire au jalon 8, pas relancée
  au jalon 9) : `docs/jalon9.md`, section 8.

## Pistes notées (plus tard)
- Jalon 11 (voir `jalon11.md`, section 8) : presse-papiers interne (pas `CF_HDROP`) ;
  tri « Type » par extension ; transferts invisibles après réouverture de la fenêtre ;
  arbre limité à 500 enfants affichés.
- Jalon 10 :
  - renommage : course **corrigée au jalon 11** (`MoveFileExW` sans remplacement) ;
  - boîte « supprimer définitivement ? » de Windows sans fenêtre parente : peut s'ouvrir
    derrière l'explorateur ;
  - taille de la fenêtre de l'explorateur : retenue au jalon 18 (icônes de Windows :
    faites au jalon 11).
- Jalon 4 : pages scannées en CCITT/JBIG2 toujours non décodées (ICCBased fait au
  jalon 19 : à revérifier sur les 70 pages de 337 du jalon 4).
- Jalon 5 :
  - clés sans accents « périmées » après suppression (voir `jalon5.md`, section 14) ;
  - `fusion_pendant_les_modifications` n'est qu'un test de fumée ;
  - mise à niveau d'un vrai index au format 1 jamais essayée.
- Jalon 6 :
  - extraits : extraire une seule page d'un PDF au lieu de tout le document ;
  - montrer la meilleure occurrence, pas la première ;
  - plusieurs dossiers indexés (changement du manifeste) ;
  - installeur NSIS jamais construit ;
  - redimensionnement d'une fenêtre sans bordure non vérifié.

## Jalon 19 terminé (branche `jalon19` fusionnée dans `main`, 2026-11-15)
- `docs/jalon19.md`. MANIFEST v4 (version de l'extraction : index reconstruit quand elle
  change), en-têtes DOCX, OCR des images DOCX/PPTX, pages à l'envers (osd + GDI+), images
  PDF ICCBased, purge du cache OCR corrigée, fautes dans le suffixe (27/30 au lieu de
  17/30), WAND mesuré et écarté (OR de 5 mots très fréquents : 36 ms dont 17 de score),
  formats Excel dans l'aperçu, diapositives à leur place (vu hors écran seulement).
  362 tests verts. Installeur reconstruit depuis la fusion (`bc0eb8e`), jamais lancé.
  Suite : seulement sur demande.
- **Attention** : un index v4 n'est pas lisible par l'application du jalon 18 ; au premier
  démarrage de la nouvelle, l'index est reconstruit en entier.

## Jalon 20 terminé (branche `jalon20` fusionnée dans `main`, 2026-11-15)
- `docs/jalon20.md`. Pages de PDF non décodables (CCITT, JBIG2…) rendues par Windows pour
  l'OCR (Documents : 70 pages non prises en charge → 0) ; diapositives en couleurs
  (`extract/color.rs` ; 336 diapos en couleurs sur 386 placées, sur les fichiers de
  l'auteur) ; graphiques d'Office dans l'aperçu (`extract/chart.rs`, `ChartView.vue`).
- `extract::VERSION` 2 : index reconstruit au premier démarrage (MANIFEST toujours v4).
- **GitHub** : `origin` = https://github.com/olprezv/Peyl (privé). `main` poussé au
  jalon 19 ; **le jalon 20 n'est pas poussé** (attendre la demande de l'auteur).
- Vu hors écran seulement (Chrome headless, faux pont), jamais dans la vraie fenêtre.
- **En pause (2026-11-15)** : tout est commité et fusionné dans `main` (447d6f2), 373 tests
  verts. Installeur du jalon 20 **reconstruit le 2026-11-16** depuis `main`, jamais lancé.
