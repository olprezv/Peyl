# Jalon 12 : une vraie application

Statut : **terminé** (code et installeur construits ; l'installeur n'a pas été exécuté,
voir section 6). Jusqu'ici, IndexFiles ne se lançait que par `cargo run`, sous la forme
d'une fenêtre cachée dans la zone de notification. Il s'installe maintenant comme
n'importe quel programme : un installeur, une entrée dans le menu Démarrer, une icône,
une désinstallation propre. Et un double-clic ouvre l'**explorateur**, devenu la fenêtre
principale. Format sur disque **inchangé**.

Les décisions :

| Question | Choix |
|---|---|
| Que fait un double-clic ? | Ouvrir l'explorateur. La recherche type Spotlight reste au raccourci global. |
| Où installer ? | Installeur par utilisateur, page « Dossier d'installation » pour choisir `D:\Programs\IndexFiles`. |
| Proposer D: d'office ? | Non : il faudrait recopier et maintenir tout le modèle NSIS de Tauri (section 3.3). |
| Télécharger NSIS ? | Oui, une fois (outil de compilation, section 3.4). |

---

## 1. Le lancement

| Comment | Ce qui s'ouvre |
|---|---|
| double-clic, menu Démarrer, bureau | l'explorateur |
| relancer alors qu'IndexFiles tourne déjà | l'explorateur de l'instance en cours (une seule instance) |
| clic sur l'icône de la zone de notification | l'explorateur |
| menu de cette icône | Explorateur, Rechercher, Réglages, Quitter |
| raccourci global (réglages) | la fenêtre de recherche, comme avant |
| démarrage de Windows (option, `--hidden`) | rien : IndexFiles tient l'index à jour, en silence |
| `indexfiles-app --explorer <dossier>` | l'explorateur sur ce dossier |
| `indexfiles-app --explorer --home` | l'accueil : onglet Accueil activé, ou ouvert à côté des autres (ajouté le 2026-12-02 ; déjà lancé, événement `explore-home`) |

Fermer l'explorateur ne quitte pas IndexFiles : la surveillance du dossier indexé
continue, dans la zone de notification. « Quitter » l'arrête, proprement (dernière
validation de l'index, copies en cours annulées, jalon 11). C'est le fonctionnement des
outils de recherche de fichiers comme Everything : l'index n'est utile que s'il reste à
jour.

**Premier lancement.** Avant le jalon 12, sans dossier indexé, l'application ouvrait les
réglages. Maintenant, l'explorateur s'ouvre directement, puisqu'il parcourt les lecteurs
sans index. Un bandeau dit que la recherche est vide et propose « Choisir un dossier à
indexer », qui ouvre les réglages. Un bouton Réglages est aussi dans la barre de
l'explorateur (commande `open_settings`).

Les créations de fenêtre depuis le menu de la zone de notification et depuis une
deuxième instance passent par `spawn_explorer` (un thread à part) : sous Windows, créer
une fenêtre dans un gestionnaire d'événement bloque Tauri (`jalon10.md`, section 8).

---

## 2. Ce que l'installeur fait

Construit par `npm run bundle` (dans `ui/`) :
`target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe`, **3,1 Mo** (l'application
seule fait 13,5 Mo, avec ses informations de débogage).

Lu dans le script NSIS généré (`target\release\nsis\x64\installer.nsi`) :

- **Par utilisateur** (`installMode: currentUser`) : pas de droits d'administrateur, rien
  dans `Program Files`, rien pour les autres comptes.
- **Page « Dossier d'installation »** : proposé `%LOCALAPPDATA%\Programs\IndexFiles`, à
  remplacer par `D:\Programs\IndexFiles`. Ce choix est retenu dans le registre
  (`HKCU\Software\IndexFiles\IndexFiles`) : une mise à jour réinstalle au même endroit.
- **En français** (`languages: ["French"]`), sans sélecteur de langue.
- **Raccourcis** dans le menu Démarrer (et sur le bureau, si on coche la case à la fin).
- **WebView2 n'est jamais téléchargé** (`webviewInstallMode: skip`) : il est déjà dans
  Windows 11. L'installeur n'ouvre aucune connexion.
- **Désinstallation** (Paramètres → Applications) : retire les fichiers, les raccourcis, et
  l'entrée « lancement au démarrage » du registre. Avec la case « Supprimer les données
  de l'application », elle retire aussi :
  - le dossier de WebView2 (`%LOCALAPPDATA%\fr.indexfiles` : préférences de la page,
    onglets) ;
  - **l'index, les réglages et le cache OCR** (`%LOCALAPPDATA%\IndexFiles`). Le modèle de
    Tauri ne le faisait pas : ajouté par un crochet (`crates/app/installer-hooks.nsh`,
    macro `NSIS_HOOK_POSTUNINSTALL`), jamais pendant une mise à jour. C'est aussi le
    dossier de l'index du CLI, qui part avec. Tes fichiers indexés, eux, ne sont jamais
    touchés : l'index n'en contient que le texte extrait.

**Identifiant.** `fr.indexfiles.app` est devenu `fr.indexfiles` (Tauri prévient qu'un
identifiant en `.app` gêne sous macOS). C'était le moment, avant toute installation.
Seul effet sur cette machine : les préférences de page des essais précédents (tri,
onglets) repartent de zéro.

---

## 3. Les choix, expliqués

### 3.1 Pourquoi un installeur par utilisateur

Sans droits d'administrateur, l'installation ne demande rien (pas de fenêtre UAC), et
l'application ne peut rien écrire hors du profil. C'est aussi ce que Tauri recommande pour
une application sans service système. Le lancement au démarrage (réglages) passe par la
clé `Run` de l'utilisateur : rien d'autre à installer.

### 3.2 L'index reste dans `%LOCALAPPDATA%\IndexFiles`

L'application s'installe où tu veux, mais **l'index et les réglages restent dans
`%LOCALAPPDATA%\IndexFiles`, donc sur C:**, comme au jalon 6. Ils ne sont pas dans le
dossier d'installation, et c'est voulu : une mise à jour ou une réinstallation ne les
efface pas, et le CLI les retrouve. Pour les mettre sur D: aujourd'hui, il faut définir
la variable `INDEXFILES_DATA_DIR`. Un réglage « emplacement de l'index » (avec le
déplacement des fichiers) est une piste pour plus tard.

### 3.3 Pourquoi D: n'est pas proposé d'office

Tauri n'offre aucune option pour le dossier proposé : il est écrit dans son modèle NSIS
(`installer.nsi`, environ 900 lignes). Les crochets (`installerHooks`) n'interviennent
qu'après la page de choix. Le proposer d'office voudrait dire recopier tout le modèle
dans le dépôt et le refaire à chaque mise à jour de Tauri. Le choix a donc été de garder
le modèle et la page de choix.

### 3.4 NSIS, téléchargé une fois

Pour construire l'installeur, la CLI de Tauri a téléchargé NSIS 3.13 et
`nsis_tauri_utils.dll` depuis GitHub, avec vérification de leur empreinte, dans
`%LOCALAPPDATA%\tauri`. C'est un outil de **compilation**, comme `npm install` :
l'application et l'installeur, eux, n'ouvrent aucune connexion.

---

## 4. Ce qui n'a pas changé

- **Pas de signature de code.** Au premier lancement de l'installeur, Windows SmartScreen
  peut afficher « Windows a protégé votre ordinateur » (éditeur inconnu). « Informations
  complémentaires » puis « Exécuter quand même ». Un certificat de signature est payant.
- **Version 0.1.0.** Le numéro (dans `tauri.conf.json`) apparaît dans le nom de
  l'installeur et dans Paramètres → Applications ; il faudra l'augmenter à chaque version
  installée, pour que Windows voie une mise à jour.
- **Les essais** se font toujours avec `cargo run` et `INDEXFILES_DATA_DIR` vers un
  dossier temporaire : l'application installée et celle de développement partagent sinon
  le même index et les mêmes réglages.

---

## 5. Comment installer

```powershell
cd ui
npm run bundle          # vue-tsc + vite, compilation release, installeur NSIS
# → D:\Code\IndexFiles\target\release\bundle\nsis\IndexFiles_0.1.0_x64-setup.exe
```

1. Lancer `IndexFiles_0.1.0_x64-setup.exe` (SmartScreen : section 4).
2. Page « Dossier d'installation » : `D:\Programs\IndexFiles`.
3. À la fin, « Lancer IndexFiles » : l'explorateur s'ouvre, avec le bandeau « Choisir un
   dossier à indexer » si aucun index n'existe encore. S'il existe déjà un index du CLI
   ou des essais dans `%LOCALAPPDATA%\IndexFiles`, il est repris.
4. Dans les réglages : le dossier de tes cours, le raccourci, et, si tu veux, le
   lancement au démarrage de Windows.

Désinstaller : Paramètres → Applications → IndexFiles.

---

## 6. Ce qui n'est pas vérifié

- **L'installeur n'a pas été exécuté** : il installerait sur ta machine (raccourcis,
  registre), et ses fenêtres s'ouvriraient sur ton écran. Ce qui est vérifié : sa
  construction (le script NSIS, crochet compris, compile), et le contenu du script
  généré (section 2).
- **Le double-clic** ouvre l'explorateur par le même code que `--explorer`, vérifié avec
  une fenêtre invisible (`jalon10.md`, section 8). Le lancement sans argument, fenêtre
  visible, n'a pas été fait (écran).
- La **désinstallation avec la case cochée** (le crochet) n'a pas été essayée.

---

## 7. Tests

Pas de test automatique nouveau : ce jalon change le lancement (Tauri) et l'emballage,
que `cargo test` ne couvre pas. Les 269 tests restent verts ; `cargo clippy` est sans
avertissement ; l'installeur se construit sans avertissement.

---

## 8. Suite possible (sur demande)

1. Un réglage **emplacement de l'index** (le mettre sur D:), avec déplacement des fichiers.
2. **Plusieurs dossiers indexés** (`docs/jalon11.md`, section 11).
3. **Retenir la taille et la position** de la fenêtre de l'explorateur.
4. Le **numéro de version** augmenté à chaque installation, et un journal des changements.
