# À faire à la reprise (état au 2026-11-13, fin de journée)

Jalon 10 **terminé et commité** : l'explorateur de fichiers. Une deuxième fenêtre parcourt
tous les lecteurs, montre l'état d'index de chaque fichier, cherche dans le dossier affiché
(par le nom et par le contenu), renomme sans écraser, crée des dossiers et envoie à la
Corbeille (jamais de suppression définitive). Les 249 tests passent (un de plus, lancé à la
main, utilise la vraie Corbeille). Explication et mesures : `docs/jalon10.md`. Rien n'est en
cours.

## À faire par l'auteur
- **Essayer l'explorateur** (rien de visuel n'a pu être vu) : `docs/jalon10.md`, sections 13
  et 15. Zone de notification → « Explorateur », Ctrl+E dans la fenêtre de recherche, ou
  `indexfiles-app --explorer <dossier>`. À regarder : liste virtuelle, menu contextuel,
  renommage (F2), confirmation de la Corbeille (Suppr), « Copier le chemin » (Ctrl+Maj+C,
  non essayé dans WebView2).
- **Deux fichiers de test sont dans ta Corbeille** (`indexfiles-test-corbeille-a.txt`,
  `indexfiles-test-corbeille b.txt`), déposés par le test `corbeille_vraie` : à vider.
- **Essayer la fenêtre** (rien de visuel n'a pu être vérifié, l'écran était utilisé) :
  `docs/jalon6.md`, section 15. D'abord avec `INDEXFILES_DATA_DIR` vers un dossier
  temporaire, puis sur tes vrais cours.
- **Décider pour WebView2** (`docs/jalon6.md`, sections 9.3 et 13) : le runtime de
  Microsoft ouvre une connexion vers `52.96.x.x:443` que les arguments de Chromium ne
  coupent pas. Il occupe aussi 329 Mo de mémoire (jalon 7, section 8.3).
- **Antivirus** (jalon 7, section 3) : la première lecture de chaque fichier est freinée
  par l'antivirus installé (24 min pour 66 000 fichiers HTML). Rien n'a été changé dans
  ses réglages ; une exclusion du dossier indexé serait un choix de sécurité à faire
  soi-même.
- Ouvrir depuis l'application un fichier au chemin de plus de 260 caractères (non vérifié :
  `explorer.exe` a ses propres limites).
- Dire quels lecteurs PDF et éditeurs tu utilises, si tu veux l'ouverture « à la bonne
  page ou ligne ».

## Questions réglées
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
- Jalon 11 possible : `docs/jalon10.md`, section 16 (copier/coller et déplacer, ouvrir à
  la bonne page, filtres `type:` et `modifié:`, onglets, icônes de Windows, plusieurs
  dossiers indexés).
- Pistes de performance restantes : `docs/jalon9.md`, section 8 (analyse hors découpage,
  extraction des PDF, taille/date sur le thread appelant, phrases à mots fréquents).
- **Refaire les mesures sur une machine au repos** : les jalons 8 et 9 ont été mesurés sur
  un portable très chargé ; à 1 thread, le gain du jalon 9 n'a pas pu être établi.
- Mesurer l'indexation de la doc Rust (arrêtée faute de mémoire au jalon 8, pas relancée
  au jalon 9) : `docs/jalon9.md`, section 8.

## Pistes notées (plus tard)
- Jalon 10 :
  - renommage : petite course entre la vérification et `rename` (`MoveFileExW` sans
    remplacement la fermerait) ;
  - boîte « supprimer définitivement ? » de Windows sans fenêtre parente : peut s'ouvrir
    derrière l'explorateur ;
  - taille de la fenêtre de l'explorateur non retenue ; icônes de Windows absentes.
- Jalon 3 : fautes dans le suffixe (`convolutoin`) ; WAND.
- Jalon 4 : 70 pages scannées sur 337 dans un encodage non géré (CCITT/JBIG2 ?) ; OCR des
  images incluses dans les DOCX/PPTX ; en-têtes et pieds de page DOCX ; images à
  l'envers (180°).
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
