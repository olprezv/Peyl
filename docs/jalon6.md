# Jalon 6 : ce qui se passe, expliqué

Le jalon 6 donne à IndexFiles une **fenêtre** :

1. un **raccourci global** (`Alt+Shift+Space` par défaut) ouvre une fenêtre sans bordure,
   au premier plan, le curseur dans le champ de recherche ;
2. chaque frappe lance une recherche dans l'index ; les résultats s'affichent avec un
   **extrait** du passage trouvé, **mots surlignés** ;
3. `Entrée` ouvre le fichier, `Ctrl+Entrée` le montre dans l'Explorateur, `Échap` ferme ;
4. l'index est **tenu à jour en continu** (le watcher du jalon 5 tourne dans
   l'application) ; l'application vit dans la zone de notification ;
5. tout reste **local** : aucun serveur, pas même pendant le développement.

Le cœur est appelé **directement** : pas de sous-processus, pas de CLI entre les deux.
Tout ce qui est logique (extraits, interruption, moteur de l'application) est écrit hors
de Tauri et testé avec `cargo test`.

Les trois questions laissées ouvertes au jalon 5 sont tranchées en section 10.

---

## 1. En bref

```powershell
cd ui
npm install          # une fois (télécharge Vue, Vite, la CLI Tauri)
npm run app          # construit l'interface, compile et lance l'application
```

Au premier lancement, la fenêtre des réglages s'ouvre : on choisit le dossier à indexer.
S'il existe déjà un index du CLI (`%LOCALAPPDATA%\IndexFiles\index`), l'application le
**reprend** (même dossier, même option OCR) au lieu de le reconstruire.

Pour un essai qui ne touche pas à l'index réel :

```powershell
$env:INDEXFILES_DATA_DIR = "$env:TEMP\ixf6"     # réglages et index ici
npm run app
```

Ce qui a été construit :

```
crates/core/src/snippet.rs     extraits surlignés (nouveau, testé)
crates/core/src/sync.rs        + interruption (BuildOptions::cancel)
crates/core/src/watch/         + thread en arrière-plan (win32 : SetThreadPriority)
crates/app/                    l'application Tauri (nouveau crate)
  src/engine.rs                le moteur, SANS Tauri (testé)
  src/settings.rs              réglages JSON (testé)
  src/shell.rs                 ouvrir / montrer dans l'Explorateur
  src/main.rs                  fenêtre, raccourci, zone de notification, commandes
  tauri.conf.json              fenêtre, CSP, arguments de WebView2
  capabilities/default.json    ce que le JavaScript a le droit de faire
ui/                            l'interface Vue 3 (TypeScript)
```

---

## 2. Vue d'ensemble

```text
 ┌─────────────── processus indexfiles-app.exe ───────────────────────────┐
 │                                                                          │
 │  WebView2 (ui/dist, servi par tauri.localhost, intercepté)               │
 │   App.vue ── SearchView.vue ── SettingsView.vue                          │
 │       │  invoke("search", {seq, query})        ▲ événements             │
 │       ▼  (IPC : ipc.localhost, intercepté)     │ "status", "shown"      │
 │  main.rs : commandes ─────────────────────────┘                         │
 │       │                                                                  │
 │  engine.rs ── Arc<Index> ──► snapshot() ──► search() / snippet           │
 │       │            ▲                                                     │
 │       └─ thread « indexfiles-watch » (arrière-plan) : watch::run         │
 │                    └─ thread « indexfiles-merge » : fusions              │
 └──────────────────────────────────────────────────────────────────────────┘
```

Chaque frappe : `search` prend un **instantané** de l'index (une incrémentation de
compteur, jalon 5), cherche dedans, renvoie au plus 50 résultats. Puis l'interface
demande les **extraits** par lots de 8, dans le même instantané. Pendant ce temps, le
watcher peut valider de nouveaux segments : la recherche ne l'attend jamais, et il ne
l'attend jamais non plus.

---

## 3. Les extraits surlignés (`core/src/snippet.rs`)

### 3.1 Le problème

L'index ne stocke **pas** le texte des documents : seulement, pour chaque terme, les
**positions** où il apparaît (le 1er token, le 412e…). C'est un choix du jalon 2 (la
taille de l'index). Pour montrer « …le critère de **Nyquist** impose… », il faut donc
**relire le fichier**.

### 3.2 La solution : retrouver les positions

On relit le fichier avec **les mêmes options qu'à l'indexation**, puis on le redécoupe
**exactement** comme `InMemoryIndex::add_document` : unité par unité (page, ligne,
paragraphe, diapo), chaque token, mot vide compris, prend la position suivante.

```text
texte relu :   « Théorème de Pythagore expliqué »      (ligne 2)
tokens     :    Théorème  de  Pythagore  expliqué
positions  :       7       8      9         10
octets     :     [0..9]  [10..12] [13..22] [23..32]
```

`Tokenized` garde, pour chaque position, l'intervalle d'octets du token dans le texte
(`tokens[p]`), plus les unités et leurs positions de départ. La position 9 de l'index
**redevient** « Pythagore », sans réanalyser le texte.

### 3.3 Quoi surligner : `query::highlights`

`highlights(index, requête, docs)` résout la requête **comme la recherche** (même
`plan::build`) et renvoie, pour chaque document, les intervalles de positions à
surligner :

| Feuille de la requête | Positions surlignées |
|---|---|
| un mot | toutes les occurrences de **tous** ses termes : racines française et anglaise, forme sans accents, termes proches d'une faute de frappe |
| une phrase | sa première occurrence, **en entier** : `first ..= first + span` (mots vides compris) |
| un mot sous une négation | jamais |

C'est ce qui rend le surlignage exact : `fourrier` surligne « Fourier », `ELEVE` surligne
« élève », `transformée` surligne « transformées » et « transformation ». Il fallait
pour les phrases un champ de plus, `PhraseHits::span` (l'écart entre le premier et le
dernier mot retenu de la phrase), calculé là où la phrase est cherchée.

Les intervalles sont triés et fusionnés (`(3,3)` et `(4,4)` donnent `(3,4)`) : deux mots
voisins donnent un seul trait de surligneur.

### 3.4 La fenêtre de l'extrait

Autour du **premier** intervalle (c'est aussi la localisation du résultat, « ligne 2 ») :

1. on reste **dans l'unité** de ce premier mot (la même page, la même ligne) ;
2. 60 caractères avant le début du mot, 180 après (`CONTEXT_BEFORE`, `CONTEXT_AFTER`) ;
3. on recale sur des tokens entiers : jamais de mot coupé ;
4. les blancs (sauts de ligne, tabulations, `\r`) deviennent une espace ;
5. `cut_before` / `cut_after` disent si l'unité continue (l'interface affiche « … »).

Le résultat est une liste de morceaux `Fragment { text, highlight }`, **non échappés** :
l'interface les affiche comme du **texte** (`{{ f.text }}` de Vue), jamais comme du
HTML. Un fichier qui contiendrait `<script>` s'affiche donc tel quel, sans danger.

### 3.5 Les garde-fous

Surligner le mauvais mot serait pire que ne rien montrer. Deux vérifications :

| Vérification | Si elle échoue |
|---|---|
| taille et date du fichier = celles de l'indexation | `SnippetError::Changed` : « fichier modifié depuis son indexation » |
| le texte relu donne le même nombre de tokens **et** les mêmes débuts d'unités que l'index | `SnippetError::Mismatch` |

La deuxième attrape les cas où l'extraction ne redonne pas le même texte : une page
scannée dont le texte OCR n'est plus dans le cache, un extracteur modifié entre deux
versions. Le watcher réindexe un fichier modifié en ~2 s : le premier cas est bref.

### 3.6 L'OCR : jamais relancé pour un extrait

Repasser une image à Tesseract coûte des secondes, et le texte reconnu pourrait différer
d'un octet, ce qui décalerait les positions. `Ocr::cache_reader(dossier, langues)` est
un OCR qui **ne lance jamais Tesseract** : il relit le cache du jalon 4 (même clé :
chemin, taille, date, page, **langues**), sinon `OcrError::NotCached`. Testé : 3 extraits
d'images et de PDF scanné, `recognized == 0`.

### 3.7 Le coût, et le cache de l'application

Relire un PDF de 300 pages pour chaque frappe serait trop lent. L'application garde
donc les derniers documents relus (`DocCache` dans `engine.rs`) : au plus 32 documents
et 32 Mo de texte, le plus ancien sort en premier. Un document plus gros que 16 Mo n'y
entre pas. La clé est `(chemin, FileStamp)` : un fichier modifié n'est jamais servi
depuis le cache. Et l'interface ne demande que les extraits des résultats affichés, par
lots de 8, les premiers d'abord : la liste apparaît avant les extraits.

---

## 4. Interrompre une réconciliation (`BuildOptions::cancel`)

Au jalon 5, `watch::run` ne regardait son drapeau `stop` qu'**entre deux lots**. Pendant
une première indexation (13 minutes sur la documentation de Rust), quitter l'application
ou changer de dossier aurait attendu la fin.

`BuildOptions::cancel: Option<Arc<AtomicBool>>` est vérifié **entre deux fichiers**.
L'application y met le même drapeau que `stop`. Les règles :

| Situation | Ce qui est validé | Ce qui est supprimé |
|---|---|---|
| passe normale interrompue | ce qui a été lu | **rien** : ce qui n'a pas été parcouru n'a pas été vu |
| reconstruction interrompue | **rien** : l'ancien index reste entier | rien |

`SyncReport::interrupted` le signale. Testé : un dossier supprimé pendant une passe
interrompue n'est pas retiré de l'index (la passe suivante, complète, le retire) ; une
reconstruction interrompue laisse l'ancien index lisible ; `watch::run` rend la main
avant la fin de la première passe.

Un seul fichier peut encore retarder l'arrêt : un gros PDF, ou une image passée à l'OCR
(120 s au plus). `Engine::shutdown` n'attend donc que **5 s** ; au-delà, le thread finit
seul. Ce n'est jamais dangereux : une validation est atomique (jalon 5).

---

## 5. Priorité basse pour un seul thread

Le CLI baisse la priorité de **tout le processus** (`SetPriorityClass`). Dans
l'application, ce serait aussi baisser l'interface : la frappe deviendrait moins
réactive quand la machine travaille.

`watch::background_thread()` appelle `SetThreadPriority(GetCurrentThread(),
THREAD_MODE_BACKGROUND_BEGIN)` : Windows baisse la priorité **CPU, disque et mémoire**
du seul thread appelant. C'est mieux que la priorité CPU seule : la lecture des fichiers
(le vrai coût d'une indexation, jalon 2) passe aussi après les autres programmes. Le
thread de surveillance et le thread de fusion l'appellent au démarrage.

Deux fonctions de plus dans la FFI de `watch/win32.rs` (`GetCurrentThread`,
`SetThreadPriority`), avec un commentaire `SAFETY`. C'est toujours le seul fichier du
projet qui contient du code `unsafe`. La crate de l'application est en
`#![deny(unsafe_code)]`.

---

## 6. Le moteur de l'application (`crates/app/src/engine.rs`)

`Engine` ne connaît pas Tauri : l'interface lui donne une fonction `notify` (appelée à
chaque changement d'état) et appelle ses méthodes. L'explorateur de fichiers prévu à
long terme pourra s'en servir tel quel.

### 6.1 Trois modes

| Mode | Quand | Recherche | Mise à jour |
|---|---|---|---|
| **écrivain** | l'application obtient le verrou de l'index | instantanés de l'`Index` | thread `watch::run` |
| **lecture seule** | un `indexfiles watch` tient le verrou (`StoreError::Locked`), ou l'écriture est impossible (dossier introuvable, Tesseract absent) | `DiskIndex`, relu quand la date du `MANIFEST` change | celle de l'autre programme |
| **sans dossier** | premier lancement | — | — |

En lecture seule « verrou pris », l'application **réessaie** de devenir écrivain chaque
fois que la fenêtre s'ouvre (`retry_writer`) : on arrête le `watch` du CLI, l'application
prend le relais toute seule. Testé.

Le repli en lecture seule vaut aussi pour les pannes : dossier indexé introuvable
(disque débranché) ou OCR demandé sans Tesseract. On cherche dans l'index existant
plutôt que de ne rien montrer, et la barre d'état dit pourquoi. Pour l'OCR, c'est
indispensable : réconcilier un index « avec OCR » sans Tesseract retirerait toutes les
images de l'index.

### 6.2 L'état (`Status`) et ses phases

`NoFolder`, `Indexing` (première passe), `Watching` (à jour), `ReadOnly`, `Error`. Le
nombre de documents et la génération sont lus dans l'instantané **au moment de la
demande** : pendant une longue première indexation, l'interface relit l'état toutes les
1,5 s et voit le compte grandir à chaque lot validé (64 Mo de budget, jalon 5).

### 6.3 Les identifiants de documents et le numéro de requête

Un identifiant de document (`DocId`) ne vaut que **dans un instantané** : une fusion les
renumérote. L'application garde donc la dernière recherche (`LastSearch` : numéro,
requête, instantané), et `snippets(seq, docs)` travaille dans **cet** instantané. Si une
recherche plus récente a eu lieu, elle renvoie une liste vide : l'interface ne l'aurait
pas affichée.

Côté interface, chaque requête a un numéro croissant ; une réponse plus ancienne que la
dernière requête envoyée est ignorée. Sans ça, en tapant vite, la réponse à « fou »
pourrait arriver après celle à « fourier » et l'écraser.

### 6.4 Reprendre l'index du CLI

Au premier lancement (aucun dossier dans les réglages), `Engine::existing_index` lit le
`MANIFEST` existant : dossier indexé et option OCR. Les réglages les reprennent. Sans
cela, l'application ouvrirait l'index avec un autre dossier ou une autre option OCR, et
le reconstruirait (`Rebuild::OtherRoot`, `OcrChanged`). Une reconstruction ne se fait
que sur demande explicite, après confirmation dans les réglages.

### 6.5 Réglages (`settings.rs`)

`%LOCALAPPDATA%\IndexFiles\settings.json`, à côté de l'index :

```json
{
  "root": "D:\\Cours",
  "ocr": false,
  "tesseract": null,
  "excludes": ["brouillons"],
  "shortcut": "Alt+Shift+Space",
  "autostart": false
}
```

- Un champ absent prend sa valeur par défaut (un fichier d'une version précédente reste
  lisible).
- Un fichier abîmé donne les valeurs par défaut, et l'original est gardé en
  `settings.json.bak`.
- Un **BOM UTF-8** est accepté (fichier retouché au Bloc-notes). Ce cas a été trouvé
  pendant l'essai : PowerShell 5.1 écrit un BOM, et `serde_json` le refusait.
- Écriture atomique (fichier temporaire, puis renommage).
- `INDEXFILES_DATA_DIR` remplace tout le dossier de données : pour les essais, jamais
  l'index réel.

---

## 7. La fenêtre (`crates/app/src/main.rs`)

| Comportement | Comment |
|---|---|
| raccourci global | `tauri-plugin-global-shortcut` (`RegisterHotKey`) ; un raccourci pris par un autre programme n'empêche pas le démarrage : l'erreur s'affiche dans les réglages |
| ouvrir / fermer | le raccourci bascule ; `Échap` ferme ; **perdre le focus ferme** (comme Spotlight), sauf pendant la boîte « choisir un dossier » |
| fermer la fenêtre | la cache : l'application reste dans la zone de notification ; « Quitter » (menu de l'icône) arrête le watcher proprement puis quitte |
| une seule instance | relancer l'application montre la fenêtre existante (`tauri-plugin-single-instance`), sans deuxième écrivain |
| démarrage de Windows | option (décochée par défaut) ; lancée avec `--hidden`, la fenêtre ne s'ouvre pas |
| commandes | `#[tauri::command(async)]` : la documentation de Tauri 2 le confirme, une commande synchrone tourne sur le **thread principal**, celui de l'interface ; recherche et extraits n'y passent jamais |

**Pourquoi `Alt+Shift+Space` ?** `Alt+Space` ouvre le menu système de toute fenêtre
Windows (et PowerToys Run l'utilise). Tout raccourci avec `Ctrl+Alt` est à éviter sur un
clavier français : c'est `AltGr`, qui sert à taper `@`, `#`, `{`.

**Ouvrir un fichier** passe par `explorer.exe` (application par défaut ; `/select,`
pour le montrer dans son dossier), avec la bibliothèque standard : ni plugin, ni code
`unsafe`. La commande vérifie d'abord que le chemin est **un document de l'index** :
une page compromise ne pourrait pas faire ouvrir un exécutable quelconque.

---

## 8. L'interface (`ui/`)

Vue 3 en TypeScript, compilée par Vite en un fichier JS (80 Ko) et un CSS (9 Ko).

- **`api.ts`** : les huit commandes et leurs types, rien d'autre. Pas de `fetch`.
- **`SearchView.vue`** : champ, liste, extraits. Clavier : `↑` `↓` `PageUp`
  `PageDown`, `Entrée`, `Ctrl+Entrée`, `Échap` (vide le champ, puis ferme), `Ctrl+,`
  (réglages). Une requête momentanément invalide pendant la frappe (`nyquist OR`) garde
  les résultats précédents et donne la raison entre parenthèses.
- **`SettingsView.vue`** : dossier, OCR, raccourci, démarrage, exclusions. Changer de
  dossier ou d'option OCR demande confirmation (« Reconstruire l'index »).
- Requête vide : une aide sur la syntaxe (phrase, `-mot`, `OR`, fautes, `~`), avec de
  vrais exemples.

**Le design.** Une seule audace : le **surligneur**. Les mots trouvés sont marqués comme
au Stabilo sur une fiche de révision, d'un trait jaune aux bords irréguliers et
légèrement penché (`linear-gradient` à 100°, `box-decoration-break: clone` pour un
passage sur deux lignes). Le reste se tait :
- interface en Segoe UI Variable, la police de Windows 11 (c'est un lanceur, il doit
  sembler natif) ;
- extraits en **Cambria**, pour lire un passage de document et non une interface ;
  extraits de code en Cascadia Mono ;
- encre marine, papier froid, un ambre pour le résultat sélectionné ;
- thème clair ou sombre selon Windows ;
- une seule animation, un point qui respire pendant l'indexation, coupée si Windows
  demande moins d'animations ;
- aucune police téléchargée.

---

## 9. 100 % local : ce qui a été fait, et mesuré

### 9.1 Pas de serveur, même en développement

Le modèle de Tauri lance un serveur Vite (`devUrl`, port 1420) pendant le développement.
Ici, il n'y a **pas de `devUrl`** : `npm run build` produit `ui/dist/`, que Tauri
embarque et sert par son protocole interne (`http://tauri.localhost`, intercepté dans le
processus, sans socket). C'est vrai en développement comme en version publiée. On perd
le rechargement à chaud, on gagne la certitude qu'aucun port n'est ouvert.

`build.rs` crée une page d'attente si `ui/dist` manque : `cargo test --workspace` marche
sur un dépôt fraîchement cloné, sans npm.

### 9.2 Ce que la page a le droit de faire

- **CSP** stricte : `default-src 'self'`, `script-src 'self'`, `style-src 'self'`, rien
  vers l'extérieur, `connect-src` limité à l'IPC de Tauri, `object-src 'none'`.
- **Capacités** : écouter deux événements, rien d'autre. Aucun plugin n'est exposé au
  JavaScript : dialogue, raccourci, démarrage sont appelés depuis Rust.
- `freezePrototype` : le JavaScript ne peut pas modifier les prototypes de base.

### 9.3 WebView2 : la mesure

L'application lancée en version publiée (`--hidden`), on relève chaque seconde toutes les
connexions TCP et UDP de **l'arborescence de processus** (l'application et ses six
processus WebView2) :

| Étape | Connexions sortantes observées |
|---|---|
| réglages par défaut de Tauri | `52.96.62.226:443` (Microsoft) et une adresse privée sur le port 80 (détection automatique de proxy, WPAD) |
| + coupure du réseau d'arrière-plan, des mises à jour de composants, de la détection de proxy | une seule : `52.96.x.x:443` |
| + toute résolution DNS bloquée (`--host-resolver-rules="MAP * ~NOTFOUND"`) | toujours `52.96.x.x:443`, depuis le **processus principal** de WebView2 |

Les arguments passés à WebView2 (`additionalBrowserArgs` dans `tauri.conf.json`) :
réseau d'arrière-plan, mises à jour de composants, rapports de fiabilité, anti-hameçonnage,
synchronisation, pings, proxy, et toute résolution DNS, coupés. Ils remplacent ceux de
Tauri, dont on garde les trois réglages par défaut (`msWebOOUI`, `msPdfOOUI`,
`msSmartScreenProtection`).

Le **journal réseau de Chromium** (`--log-net-log`) montre que le moteur web n'a demandé
**que** `tauri.localhost` (la page, son CSS, son JS) et `ipc.localhost` (les commandes),
tous deux interceptés dans le processus. La connexion restante ne vient donc ni de
l'application, ni de la page, ni de la pile réseau du moteur web. Elle vient du runtime
WebView2 de Microsoft lui-même, hors de portée des réglages que Tauri expose.
**C'est une limite ouverte** (section 13).

---

## 10. Les trois décisions

**Extraits : relire le fichier** (section 3), plutôt que stocker le texte dans l'index.
Stocker le texte doublerait au moins la taille de l'index et changerait son format.
Relire coûte une extraction par résultat affiché, d'où le cache et les lots. Le
surlignage reste exact, puisqu'il repart des positions.

**Tesseract : non embarqué.** L'application utilise celui qui est installé (détection
automatique, ou chemin dans les réglages), comme le CLI. Les raisons :
- ses modèles français et anglais pèsent des dizaines de Mo, pour une option désactivée
  par défaut ;
- la version d'UB-Mannheim a son propre installeur ;
- le texte reconnu est mis en cache dans l'index, avec les langues dans la clé : changer
  de Tesseract ne casse rien.

Si l'OCR est activé et que Tesseract manque, les réglages le disent et l'application
reste en lecture seule (section 6.1).

**Lancement au démarrage : une option, décochée par défaut.** Elle écrit la clé
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`tauri-plugin-autostart`), avec
`--hidden` : l'application démarre dans la zone de notification et tient l'index à jour
sans ouvrir de fenêtre. Pas activée d'office : un programme qui s'inscrit tout seul au
démarrage est un comportement qu'on n'attend pas d'un outil personnel.

---

## 11. Dépendances ajoutées

Toutes hors du moteur de recherche (règle de `CLAUDE.md`) ; aucune n'ouvre de socket.

| Dépendance | Rôle | Pourquoi pas sans |
|---|---|---|
| `tauri` 2 (+ `tray-icon`) | fenêtre WebView2, IPC, icône de notification | prévu dans la stack du projet |
| `tauri-plugin-global-shortcut` | raccourci global | c'est le cœur du « type Spotlight » |
| `tauri-plugin-single-instance` | une seule instance | sinon deux écrivains, deux icônes ; il utilise un mutex nommé et un message de fenêtre, pas de réseau |
| `tauri-plugin-dialog` | boîte native « choisir un dossier » | une page web ne connaît pas les chemins absolus |
| `tauri-plugin-autostart` | clé `Run` du registre | plus sûr que réécrire l'accès au registre |
| `serde`, `serde_json` | réglages, réponses | déjà tirées par Tauri |
| npm : `vue`, `@tauri-apps/api` | l'interface | prévu dans la stack |
| npm (développement) : `vite`, `@vitejs/plugin-vue`, `typescript`, `vue-tsc`, `@tauri-apps/cli` | construction | — |

Volontairement **non** utilisés : `tauri-plugin-opener` (remplacé par `explorer.exe` et
la bibliothèque standard), les plugins `http`, `updater` et `fs`, et les polices web.

---

## 12. Mesures

Version publiée, sur ce laptop, corpus de test (10 documents) :

| Mesure | Résultat |
|---|---|
| `indexfiles-app.exe` | 12 Mo (avec les informations de débogage du profil `release`) |
| mémoire privée de l'application | **5 Mo** |
| mémoire privée des 6 processus WebView2 | ~147 Mo : le prix du moteur web |
| CPU au démarrage, toute l'arborescence | ~1,3 s |
| première compilation de Tauri (debug) | 3 min 20 ; ensuite ~35 s |
| `tauri build --no-bundle` (release) | 4 min 45 la première fois, ~40 s ensuite |

La mémoire de l'index lui-même n'a pas changé : les segments sont lus en entier (limite
du jalon 5, à revoir au jalon 7). Fait au jalon 7 : `jalon7.md`, section 8.

---

## 13. Ce qui n'est pas vérifié, et les limites

**Pas vérifié** :
- **l'apparence et le comportement de la fenêtre** : rendu, raccourci, perte de focus,
  icône de notification, ouverture des fichiers. Pendant l'essai, l'écran était utilisé
  par l'auteur. J'ai arrêté les captures d'écran dès que j'ai vu qu'elles montraient
  son écran, et je n'ai pas simulé de frappes au clavier.

  Ce qui est prouvé sans l'écran :
  - l'application démarre, lit ses réglages et indexe ;
  - la page se charge sous la CSP ;
  - le JavaScript appelle `status` par l'IPC (journal `INDEXFILES_TRACE`) ;
  - la logique est couverte par les tests du moteur et des extraits.
- **l'installeur** (`npm run bundle`, NSIS) : pas construit. `tauri build` télécharge
  NSIS à la première construction.
- un vrai dossier de cours de plusieurs milliers de fichiers dans l'application (le
  moteur est le même que le CLI, mesuré au jalon 5).

**Limites** :
- **WebView2 contacte Microsoft** (section 9.3). Ce n'est pas l'application, mais c'est
  dans son arborescence de processus. Pistes, toutes hors de l'application :
  - une stratégie de groupe WebView2 ;
  - un pare-feu ;
  - une autre interface que WebView2.

  Décision à prendre par l'auteur.
- **Pas d'ouverture « à la bonne page »** : `explorer.exe` ouvre le fichier avec
  l'application par défaut, qui ne reçoit pas de numéro de page. La localisation est
  affichée à côté du résultat. Chaque lecteur PDF a sa propre syntaxe (Edge accepte
  `#page=N`, SumatraPDF `-page N`) : à faire si l'auteur précise ses logiciels.
- **Un seul dossier indexé** (comme le CLI). Pour plusieurs dossiers, il faudrait
  plusieurs racines dans un même index : changement du manifeste.
- L'extrait montre la **première** occurrence ; un document long en a souvent de
  meilleures.
- Un extrait d'image ou de page scannée n'existe que si le texte OCR est dans le cache
  (c'est toujours le cas après une indexation avec OCR, sauf purge).
- La fenêtre ne se déplace pas : elle se recentre à chaque ouverture. Elle est déclarée
  redimensionnable, mais sans bordure Windows ; que les bords répondent à la souris
  n'est pas vérifié.

---

## 14. Les tests ajoutés (208 au total, tous verts)

**Cœur, extraits** (`snippet.rs`, 8 tests unitaires ; `tests/snippets.rs`, 6 tests
d'intégration sur un index **sur disque**) :

| Test | Ce qu'il vérifie |
|---|---|
| `mot_trouve_et_autres_flexions` | « transformée » surligne « transformées » et « transformation » |
| `sans_accents_et_faute_de_frappe` | `theorie` → « théorie », `fourrier` → « Fourier » |
| `phrase_avec_mot_vide_surlignee_en_entier` | « théorème de Pythagore » d'un seul trait, pas la deuxième occurrence |
| `negation_jamais_surlignee` | `intégrale -brouillon` ne surligne qu'« intégrale » |
| `fenetre_dans_la_bonne_ligne_sans_couper_de_mot` | fenêtre bornée, dans la bonne ligne, « … » des deux côtés |
| `crlf_et_blancs_reduits`, `positions_hors_document_sans_panique`, `plusieurs_resultats_dans_l_ordre_demande` | robustesse |
| `corpus_texte_tous_encodages` | **invariant sur tout le corpus** : chaque résultat a un extrait, dans la même unité que le résultat, avec un mot surligné ; Windows-1252, BOM + CRLF |
| `windows_1252_et_utf16_relus_a_l_identique` | chaque document du corpus se relit avec le même découpage qu'à l'indexation |
| `pdf_docx_pptx_dans_la_bonne_unite` | paragraphe 6 du DOCX, diapo 2 du PPTX, page du PDF |
| `fichier_modifie_depuis_l_indexation` | `Changed`, puis fichier supprimé : erreur, pas de panique |
| `requete_sans_mot_positif` | `-mot` seul : pas d'extrait |
| `ocr_lu_depuis_le_cache_seulement` | extraits d'images et de PDF scanné depuis le cache, **0 appel à Tesseract** ; cache vide : pas d'extrait |

**Cœur, interruption** (`tests/incremental.rs`) : `interruption_ne_supprime_rien`,
`interruption_pendant_une_reconstruction_garde_l_ancien_index`,
`watcher_arrete_pendant_la_premiere_indexation`.

**Application** (11 tests, sans fenêtre) :

| Test | Ce qu'il vérifie |
|---|---|
| `recherche_extraits_et_ouverture` | recherche, localisation, extrait surligné, cache, requête périmée ignorée, identifiant hors limites, `is_indexed` |
| `mise_a_jour_en_direct` | un fichier créé puis supprimé apparaît puis disparaît des résultats |
| `lecture_seule_puis_reprise_de_la_main` | second écrivain en lecture seule, voit les ajouts du premier, prend la main quand il s'arrête |
| `dossier_disparu_garde_l_index_cherchable` | dossier indexé déplacé : lecture seule, toujours cherchable |
| `premier_lancement_reprend_l_index_existant`, `sans_dossier` | démarrage |
| réglages (5) | absent, aller-retour, champs manquants, fichier abîmé gardé en `.bak`, BOM UTF-8 |

---

## 15. Comment tester

```powershell
cargo test --workspace                       # 208 tests (sans fenêtre)
cargo test -p indexfiles-core --test snippets
cargo test -p indexfiles-app

# L'application, sur une copie du corpus, sans toucher à l'index réel :
$t = "$env:TEMP\ixf6"; Remove-Item -Recurse -Force $t -ErrorAction Ignore
Copy-Item -Recurse tests\fixtures\corpus "$t\corpus"
$env:INDEXFILES_DATA_DIR = "$t\data"
cd ui; npm install; npm run app
```

Puis :
1. la fenêtre des réglages s'ouvre : « Parcourir… », choisir `$t\corpus`, « Enregistrer » ;
2. `Échap`, puis `Alt+Shift+Space` : la fenêtre revient, le curseur dans le champ ;
3. taper `pythagore`, puis `"théorème de pythagore"`, puis `fourrier`, puis
   `nyquist OR riemann` : regarder les mots surlignés et la localisation ;
4. `Entrée` ouvre le fichier, `Ctrl+Entrée` le montre dans l'Explorateur ;
5. créer `$t\corpus\notes\zeb.txt` contenant « Zébulon » : il est trouvé ~2 s après ;
6. dans un autre terminal, `indexfiles watch` sur le même `--index-dir` est refusé
   (l'application tient le verrou) ; à l'inverse, l'application lancée pendant un
   `watch` du CLI passe en lecture seule ;
7. cliquer ailleurs : la fenêtre se cache ; menu de l'icône de notification, « Quitter ».

Journal des commandes : `$env:INDEXFILES_TRACE = "1"` avant de lancer (visible en debug,
qui garde une console).

Version publiée : `npm run tauri -- build --no-bundle` donne
`target\release\indexfiles-app.exe` ; `npm run bundle` construit l'installeur NSIS (non
essayé).

---

## 16. Suite : jalon 7 (sur demande)

Performance, sur un vrai volume :

- **benchmark** sur plus de 20 000 fichiers : première indexation, passe sans
  changement, latence de recherche par type de requête (mot, phrase, approchée), latence
  des extraits (PDF de 300 pages), mémoire de l'application ;
- **profilage** (Windows Performance Recorder, ou `cargo flamegraph`) avant toute
  optimisation ;
- pistes déjà notées :
  - segments lus par blocs au lieu d'entiers (la RAM de l'application) ;
  - top-k avec un tas, puis WAND (requêtes à beaucoup de résultats) ;
  - recherche approchée sur un vocabulaire de 300 000 termes ;
  - fautes en fin de mot ;
  - extraction d'une seule page de PDF pour les extraits ;
  - chemins de plus de 260 caractères ;
- et la question WebView2 (section 13), selon la décision de l'auteur.
