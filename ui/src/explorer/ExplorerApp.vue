<script setup lang="ts">
// L'explorateur de fichiers (jalon 10) : une fenêtre ordinaire, qui parcourt
// tous les lecteurs et cherche dans le dossier affiché quand il est indexé.
// Jalon 11 : onglets, copier/couper/coller, glisser-déposer, transferts,
// ouverture à la bonne page.
// Jalon 14 (choisi sur maquettes) : l'accueil (accès direct, dossiers de
// cours éditables), l'escalier d'intercalaires à la place de l'arbre, la
// grille de vignettes comme vue principale (la liste reste), l'aperçu en
// grand (Espace), une couleur par dossier de cours.
import { computed, nextTick, onMounted, onUnmounted, reactive, ref, watch } from "vue";
import { perf, perfOn, scrollTest, startPerf } from "../perf";
import {
  api,
  atOf,
  downloadsProgress,
  explorer,
  favorites,
  home,
  homeConfig,
  type FavoriteView,
  onDirChanged,
  onExplore,
  onExploreHome,
  onStatus,
  onTransfer,
  openSettings,
  type At,
  type DownloadProgress,
  type EntryView,
  type ExplorerSearch,
  type Hit,
  type HomeView,
  type Listing,
  type ListOptions,
  type Snippet,
  type SortBy,
  type Status,
  type TransferMode,
  type TransferView,
  web,
  type WebInfo,
} from "../api";
import FileList from "./FileList.vue";
import Grid from "./Grid.vue";
import Home from "./Home.vue";
import RecycleBin from "./RecycleBin.vue";
import SearchResults from "./SearchResults.vue";
import Steps from "./Steps.vue";
import TransferPanel from "./TransferPanel.vue";
import Viewer from "./Viewer.vue";
import * as dnd from "./dnd";
import * as fav from "./favorites";
import { folderPrefs, isDateView, lastVisit, recordVisit, saveFolderPrefs, type FolderView } from "./folderPrefs";
import { size } from "./format";
import { keysOf, layout as groupLayout, pathKey, type DateBasis, type GroupMode, type Layout } from "./groups";
import { forget, nextGeneration } from "./thumbs";

// --- Réglages de la vue, gardés d'une ouverture à l'autre (confort seulement :
// sans stockage, on repart des valeurs par défaut).
type ViewMode = "large" | "small" | "compact" | "list";
const STORE = "indexfiles.explorer";
function loadPrefs(): { options: ListOptions; view: ViewMode } {
  const fallback = { options: { showHidden: false, sort: "name" as SortBy, descending: false }, view: "large" as ViewMode };
  try {
    const raw = localStorage.getItem(STORE);
    const saved = raw ? JSON.parse(raw) : {};
    return {
      options: { ...fallback.options, ...(saved.options ?? {}) },
      view: ["large", "small", "compact", "list"].includes(saved.view) ? saved.view : fallback.view,
    };
  } catch {
    return fallback;
  }
}
const prefs = loadPrefs();
const options = reactive<ListOptions>({ ...prefs.options });
const viewMode = ref<ViewMode>(prefs.view);
// Jalon 17 : vrai pendant une mesure qui impose la vue (`INDEXFILES_PERF=vue=…`) :
// ni la vue ni les onglets ne sont alors lus ou enregistrés (le localStorage est
// celui de l'application installée).
let measuring = false;
watch([options, viewMode], () => {
  if (measuring) return;
  try {
    localStorage.setItem(STORE, JSON.stringify({ options, view: viewMode.value }));
  } catch {
    // Stockage indisponible : tant pis.
  }
});

// Les aperçus (réglages, jalon 14), relus quand la fenêtre revient au premier plan.
const previews = ref({ thumbnails: true, full: true });
/** Jalon 25 : rouvrir les onglets de la dernière fois (réglage, désactivé par défaut). */
let restoreTabs = false;
async function readPreviews() {
  try {
    const settings = (await api.getSettings()).settings;
    const next = settings.previews;
    restoreTabs = settings.restoreTabs === true;
    if (next && !next.thumbnails && previews.value.thumbnails) forget();
    if (next) previews.value = next;
  } catch {
    // Réglages illisibles : valeurs par défaut.
  }
}

// --- État
const listing = ref<Listing | null>(null);
const status = ref<Status | null>(null);
const homeView = ref<HomeView | null>(null);
const selected = ref(new Set<string>());
const cursor = ref(-1);
let anchor = -1;
const renaming = ref<string | null>(null);
// Les onglets (jalon 11) : chacun garde son dossier et son historique. Jalon
// 14 : `dir` vaut `null` sur l'accueil, qui n'est pas un dossier (jamais une
// destination de collage, de dépôt ou de nouveau dossier).
interface Tab {
  id: number;
  dir: string | null;
  back: Array<string | null>;
  forward: Array<string | null>;
  /** L'élément sous le curseur quand on a quitté l'onglet. */
  cursorPath: string | null;
}
let tabSeq = 0;
const tabs = ref<Tab[]>([]);
const active = ref(0);
const tab = computed<Tab | undefined>(() => tabs.value[active.value]);
const atHome = computed(() => tab.value?.dir === null);
const canBack = computed(() => (tab.value?.back.length ?? 0) > 0);
const canForward = computed(() => (tab.value?.forward.length ?? 0) > 0);
const notice = ref<{ text: string; error: boolean } | null>(null);
const loading = ref(false);
const pane = ref<{
  reveal: (i: number) => void;
  toTop: () => void;
  columns?: () => number;
  /** Jalon 23 : la tuile `rows` rangées plus bas (ou plus haut), dans une grille aux sections inégales. */
  vertical?: (index: number, rows: number) => number;
} | null>(null);
const searchInput = ref<HTMLInputElement | null>(null);
const addressInput = ref<HTMLInputElement | null>(null);
const editingAddress = ref(false);
const address = ref("");
const viewing = ref(false);

// --- Jalon 22 : la vue de chaque dossier, et la mise en page par date
// Un dossier peut retenir sa vue (`folderPrefs`) ; sinon, Téléchargements est
// rangé par date, les autres suivent la vue commune (`viewMode`).
const isDownloads = (dir: string | undefined) =>
  !!dir && !!homeView.value?.downloads && norm(dir) === norm(homeView.value.downloads);
const here = ref<{ dir: string; view: FolderView | undefined; collapsed: Set<string>; basis?: DateBasis } | null>(null);
const view = computed<FolderView>(() => {
  const dir = listing.value?.dir;
  // Une mesure impose sa vue partout (jalon 17).
  if (!dir || atHome.value || measuring) return viewMode.value;
  if (here.value?.dir === dir && here.value.view) return here.value.view;
  return isDownloads(dir) ? "date" : viewMode.value;
});
const isGrid = computed(() => view.value === "large" || view.value === "small" || view.value === "compact" || view.value === "dategrid");
const groupMode = computed<GroupMode | null>(() =>
  view.value === "journal" ? "journal" : view.value === "date" || view.value === "dategrid" ? "date" : null,
);
/** Jalon 23 : la date qui range ce dossier. Téléchargements : l'arrivée ; les
 * autres : la modification (la date d'un cours copié d'une clé n'est pas son
 * arrivée). Retenue pour le dossier quand on la change. */
const basis = computed<DateBasis>(() => {
  const dir = listing.value?.dir;
  if (here.value?.dir === dir && here.value?.basis) return here.value.basis;
  return isDownloads(dir) ? "arrival" : "modified";
});
/** Copies et repères de la frise dépliés : oubliés en changeant de dossier. */
const expanded = ref(new Set<string>());
/** La visite précédente du dossier affiché. */
const previousVisit = ref<number | null>(null);
/** L'heure des dates relatives, avancée chaque minute et à chaque lecture. */
const now = ref(Date.now());
setInterval(() => (now.value = Date.now()), 60_000);

// --- Téléchargements en cours (après le jalon 22)
// Norl écrit leur progression dans un fichier local (`downloads_progress`) :
// lu chaque seconde tant qu'il y en a, toutes les 3 s sinon (10 s fenêtre
// cachée). Les autres navigateurs : `.crdownload`, `.part`… (`isPartial`), et
// dans Téléchargements, un fichier qui grossit d'une lecture à l'autre.
const norlProgress = ref(new Map<string, DownloadProgress>());
const growing = ref(new Map<string, DownloadProgress>());
const progress = computed<ReadonlyMap<string, DownloadProgress>>(() => {
  if (!growing.value.size) return norlProgress.value;
  const all = new Map(growing.value);
  for (const [k, v] of norlProgress.value) all.set(k, v);
  return all;
});
/** Un fichier qui n'a pas grossi depuis ce délai n'est plus « en cours ». */
const GROWTH_MS = 8_000;
let lastSizes = new Map<string, number>();
let lastSizesDir = "";
const lastGrowth = new Map<string, number>();
let progressTimer = 0;

/** Compare les tailles avec la lecture précédente du même dossier (Téléchargements seulement). */
function trackGrowth(next: Listing, same: boolean) {
  const t = Date.now();
  if (!same || !isDownloads(next.dir) || norm(lastSizesDir) !== norm(next.dir)) {
    lastGrowth.clear();
  } else {
    for (const e of next.entries) {
      if (e.dir) continue;
      const before = lastSizes.get(pathKey(e.path));
      if (before !== undefined && e.size > before) lastGrowth.set(pathKey(e.path), t);
    }
  }
  lastSizes = new Map(next.entries.filter((e) => !e.dir).map((e) => [pathKey(e.path), e.size]));
  lastSizesDir = next.dir;
  pruneGrowth(next.entries);
}

function pruneGrowth(list: EntryView[] = listing.value?.entries ?? []) {
  const t = Date.now();
  const out = new Map<string, DownloadProgress>();
  for (const e of list) {
    const k = pathKey(e.path);
    const at = lastGrowth.get(k);
    if (at === undefined) continue;
    if (t - at > GROWTH_MS) lastGrowth.delete(k);
    else out.set(k, { path: e.path, filename: e.name, received: e.size, total: 0, speed: 0, state: "progressing", startTime: 0, awaiting: false });
  }
  if (out.size || growing.value.size) growing.value = out;
}

async function pollProgress() {
  window.clearTimeout(progressTimer);
  let items: DownloadProgress[] = [];
  try {
    items = await downloadsProgress();
  } catch {
    // Illisible : rien en cours.
  }
  // Ceux qui attendent « Garder » sont hors de Téléchargements : l'accueil les montre.
  const next = new Map(items.filter((i) => !i.awaiting).map((i) => [pathKey(i.path), i]));
  const ended = [...norlProgress.value.keys()].some((k) => !next.has(k));
  if (next.size || norlProgress.value.size) norlProgress.value = next;
  // Un téléchargement fini : relire le dossier (taille finale).
  if (ended && listing.value && !atHome.value) refresh();
  pruneGrowth();
  const busy = next.size > 0 || growing.value.size > 0;
  progressTimer = window.setTimeout(pollProgress, document.hidden ? 10_000 : busy ? 1_000 : 3_000);
}

const grouped = computed<Layout | null>(() => {
  const l = listing.value;
  if (!l || !groupMode.value) return null;
  return groupLayout(l.entries, groupMode.value, {
    now: now.value,
    collapsed: here.value?.dir === l.dir ? here.value.collapsed : new Set(),
    expanded: expanded.value,
    lastVisit: previousVisit.value,
    progress: progress.value,
    basis: basis.value,
  });
});

/** Ce que retient un dossier, avec ses groupes repliés `collapsed`. */
function remember(dir: string, view: FolderView | undefined, collapsed: Set<string>, b?: DateBasis) {
  here.value = { dir, view, collapsed, basis: b };
  saveFolderPrefs(dir, { view, collapsed: [...collapsed], basis: b });
}

/** Change la date qui range ce dossier (jalon 23). */
function setBasis(next: DateBasis) {
  const dir = listing.value?.dir;
  if (!dir) return;
  const h = here.value?.dir === dir ? here.value : null;
  remember(dir, h?.view ?? view.value, new Set(), next);
  keepCursor();
}

/** Change la vue. Une vue par date, ou un dossier qui a déjà la sienne
 * (Téléchargements compris) : retenue pour ce dossier. Sinon : la vue commune. */
function setView(next: FolderView) {
  const dir = listing.value?.dir;
  const own = here.value?.dir === dir ? here.value?.view : undefined;
  if (dir && !atHome.value && (isDateView(next) || own || isDownloads(dir))) {
    const h = here.value?.dir === dir ? here.value : null;
    remember(dir, next, h?.collapsed ?? new Set<string>(), h?.basis);
    if (isDateView(next)) recordVisit(dir);
    return;
  }
  viewMode.value = next as ViewMode;
}

function toggleCollapse(key: string) {
  const h = here.value;
  const dir = listing.value?.dir;
  if (!dir) return;
  const collapsed = new Set(h?.dir === dir ? h.collapsed : []);
  if (collapsed.has(key)) collapsed.delete(key);
  else collapsed.add(key);
  remember(dir, h?.dir === dir ? h.view : undefined, collapsed, h?.dir === dir ? h.basis : undefined);
  keepCursor();
}

function toggleExpand(key: string) {
  const next = new Set(expanded.value);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  expanded.value = next;
  keepCursor();
}

/** Après un repli : le curseur reste sur son élément s'il est encore montré. */
function keepCursor() {
  const path = current.value?.path;
  void nextTick(() => {
    const i = path ? entries.value.findIndex((e) => e.path === path) : -1;
    cursor.value = i >= 0 ? i : Math.min(cursor.value, entries.value.length - 1);
    anchor = cursor.value;
    selected.value = new Set([...selected.value].filter((p) => entries.value.some((e) => e.path === p)));
  });
}

/** Ouvre ce qui cache `path` (groupe replié, copie, repère de la frise). */
function unfold(path: string) {
  const l = listing.value;
  const mode = groupMode.value;
  if (!l || !mode) return;
  const entry = l.entries.find((e) => e.path.toLowerCase() === path.toLowerCase());
  if (!entry) return;
  const keys = keysOf(entry, mode, now.value, progress.value, basis.value);
  if (here.value?.dir === l.dir && here.value.collapsed.has(keys.group)) {
    const collapsed = new Set(here.value.collapsed);
    collapsed.delete(keys.group);
    remember(l.dir, here.value.view, collapsed, here.value.basis);
  }
  expanded.value = new Set([...expanded.value, keys.version, keys.seg]);
}

const entries = computed(() => grouped.value?.entries ?? listing.value?.entries ?? []);
const current = computed<EntryView | null>(() => entries.value[cursor.value] ?? null);

function say(text: string, error = false) {
  notice.value = { text, error };
}

// --- La couleur du dossier de cours où l'on se trouve (jalon 14)
const norm = (p: string) => p.toLowerCase().replace(/[\\/]+$/, "");
const subject = computed(() => {
  const dir = listing.value?.dir;
  if (!dir || atHome.value) return null;
  const here = norm(dir);
  let best: HomeView["courses"][number] | null = null;
  for (const c of homeView.value?.courses ?? []) {
    const p = norm(c.path);
    if ((here === p || here.startsWith(`${p}\\`)) && (!best || p.length > norm(best.path).length)) best = c;
  }
  return best;
});
const subjectFrom = computed(() => {
  const s = subject.value;
  if (!s || !listing.value) return -1;
  return listing.value.crumbs.findIndex((c) => norm(c.path) === norm(s.path));
});

// --- Navigation
let listSeq = 0;

interface LoadOptions {
  push?: boolean;
  /** Chemin à sélectionner ; sinon, la sélection actuelle si on reste dans le même dossier. */
  select?: string | null;
}

async function load(path: string, how: LoadOptions = {}) {
  const mine = ++listSeq;
  loading.value = true;
  const t0 = performance.now();
  try {
    const next = await explorer.list(path, { ...options });
    if (mine !== listSeq) return;
    const t1 = performance.now();
    if (perfOn())
      void nextTick(() =>
        setTimeout(() =>
          perf(
            `dossier ${next.dir} (page ouverte depuis ${Math.round(performance.now())} ms) : ${next.entries.length} entrées, vue ${view.value}, liste ${Math.round(t1 - t0)} ms, affichage ${Math.round(performance.now() - t1)} ms`,
          ),
        ),
      );
    const previous = listing.value;
    const same = !atHome.value && previous?.dir === next.dir;
    if (how.push !== false && tab.value && tab.value.dir !== next.dir) {
      tab.value.back.push(tab.value.dir);
      tab.value.forward = [];
    }
    if (tab.value) tab.value.dir = next.dir;
    const keep = same ? [...selected.value] : [];
    const cursorPath = same ? current.value?.path : undefined;
    if (!same) nextGeneration();
    // Jalon 22 : la vue retenue de ce dossier, et sa visite précédente.
    if (!same) {
      const prefs = folderPrefs(next.dir);
      here.value = { dir: next.dir, view: prefs.view, collapsed: new Set(prefs.collapsed), basis: prefs.basis };
      expanded.value = new Set();
      previousVisit.value = lastVisit(next.dir);
    }
    now.value = Date.now();
    trackGrowth(next, same);
    listing.value = next;
    // Téléchargements, quelle que soit sa vue : les « nouveaux » de la carte de
    // l'accueil comptent depuis cette visite.
    if (groupMode.value || isDownloads(next.dir)) recordVisit(next.dir);
    renaming.value = null;
    // Une relecture du même dossier (changement sur le disque) ne ferme pas
    // la barre d'adresse en pleine saisie.
    if (!same) editingAddress.value = false;
    const target = next.select ?? how.select ?? null;
    if (target) {
      selectOnly(target);
    } else if (same) {
      // Même dossier relu (F5, changement sur le disque) : on garde la
      // sélection et le curseur, sur les chemins qui existent encore.
      // `entries` : les éléments montrés (jalon 22 : sans les groupes repliés).
      const shown = entries.value;
      const alive = new Set(shown.map((e) => e.path));
      selected.value = new Set(keep.filter((p) => alive.has(p)));
      const i = cursorPath ? shown.findIndex((e) => e.path === cursorPath) : -1;
      cursor.value = i >= 0 ? i : Math.min(cursor.value, shown.length - 1);
    } else {
      const shown = entries.value;
      cursor.value = shown.length > 0 ? 0 : -1;
      selected.value = new Set(cursor.value === 0 ? [shown[0].path] : []);
      void nextTick(() => pane.value?.toTop());
    }
    anchor = cursor.value;
    if (!same) {
      query.value = "";
      notice.value = null;
    }
  } catch (e) {
    if (mine === listSeq) say(String(e), true);
  } finally {
    if (mine === listSeq) loading.value = false;
  }
}

// Jalon 18 : la Corbeille, montrée à la place de l'accueil (bouton de l'accueil).
const binOpen = ref(false);
watch(atHome, (home) => {
  if (!home) binOpen.value = false;
});

/** L'accueil (jalon 14). */
function openHome(push = true) {
  binOpen.value = false;
  const t = tab.value;
  if (!t || t.dir === null) return;
  if (push) {
    t.back.push(t.dir);
    t.forward = [];
  }
  t.dir = null;
  ++listSeq;
  loading.value = false;
  listing.value = null;
  selected.value = new Set();
  cursor.value = -1;
  renaming.value = null;
  editingAddress.value = false;
  query.value = "";
  notice.value = null;
  nextGeneration();
  void loadHome();
}

async function loadHome() {
  try {
    homeView.value = await home.get();
  } catch (e) {
    say(String(e), true);
  }
}

function selectOnly(path: string) {
  const find = () => entries.value.findIndex((e) => e.path.toLowerCase() === path.toLowerCase());
  // Jalon 22 : replié (groupe, copie, frise) : on l'ouvre d'abord.
  if (find() < 0) unfold(path);
  const i = find();
  cursor.value = i;
  anchor = i;
  selected.value = new Set(i >= 0 ? [entries.value[i].path] : []);
  void nextTick(() => pane.value?.reveal(i));
}

function refresh() {
  if (atHome.value) void loadHome();
  else if (listing.value) void load(listing.value.dir, { push: false });
}

function goTo(target: string | null, select?: string | null) {
  if (target === null) openHome(false);
  else void load(target, { push: false, select });
}

function goBack() {
  const t = tab.value;
  if (!t || !t.back.length) return;
  const target = t.back.pop()!;
  t.forward.push(t.dir);
  goTo(target, t.dir);
}

function goForward() {
  const t = tab.value;
  if (!t || !t.forward.length) return;
  const target = t.forward.pop()!;
  t.back.push(t.dir);
  goTo(target);
}

function goUp() {
  const l = listing.value;
  if (atHome.value || !l) return;
  if (l.parent) void load(l.parent, { select: l.dir });
  else openHome();
}

function go(path: string) {
  void load(path);
}

/** Va au dossier d'un fichier, fichier sélectionné. */
/** Jalon 22 (carte Téléchargements) : ouvre `dir` avec ces éléments
 * sélectionnés (dépliés s'il le faut) ; `recycleThem` : puis la confirmation
 * de la Corbeille, comme la touche Suppr. */
async function showSelected(dir: string, paths: string[], recycleThem: boolean) {
  await load(dir);
  if (!listing.value || norm(listing.value.dir) !== norm(dir)) return;
  for (const p of paths) unfold(p);
  const wanted = new Set(paths.map((p) => p.toLowerCase()));
  const chosen = entries.value.filter((e) => wanted.has(e.path.toLowerCase()));
  if (!chosen.length) return;
  selected.value = new Set(chosen.map((e) => e.path));
  const i = entries.value.indexOf(chosen[0]);
  cursor.value = i;
  anchor = i;
  void nextTick(() => pane.value?.reveal(i));
  if (recycleThem) askRecycle();
}

function reveal(path: string) {
  const parent = path.replace(/[\\/][^\\/]+$/, "");
  void load(parent.endsWith(":") ? `${parent}\\` : parent, { select: path });
}

// --- Onglets (jalon 11)
function makeTab(dir: string | null): Tab {
  return { id: ++tabSeq, dir, back: [], forward: [], cursorPath: null };
}

/** Ouvre `dir` dans un nouvel onglet ; en arrière-plan si `activate` est faux
 * (clic du milieu, comme un navigateur). */
function newTab(dir: string | null, activate = true) {
  tabs.value.splice(active.value + 1, 0, makeTab(dir));
  if (activate) void switchTab(active.value + 1);
}

async function switchTab(index: number) {
  if (index < 0 || index >= tabs.value.length) return;
  if (tab.value && index !== active.value) tab.value.cursorPath = current.value?.path ?? null;
  active.value = index;
  query.value = "";
  const t = tabs.value[index];
  if (t.dir === null) {
    // Afficher l'accueil sans toucher à l'historique de l'onglet.
    t.dir = "";
    openHome(false);
  } else {
    await load(t.dir, { push: false, select: t.cursorPath });
  }
}

/** Va à l'onglet déjà ouvert sur `dir`, sinon en ouvre un. */
function focusTab(dir: string) {
  const i = tabs.value.findIndex((t) => t.dir !== null && t.dir.toLowerCase() === dir.toLowerCase());
  if (i >= 0) void switchTab(i);
  else newTab(dir);
}

/** Va à l'onglet Accueil (`--explorer --home`), sinon en ouvre un. Déjà actif,
 * il revient à l'accueil lui-même (Corbeille et recherche fermées). */
function focusHome() {
  const i = tabs.value.findIndex((t) => t.dir === null);
  if (i >= 0) void switchTab(i);
  else newTab(null);
}

function closeTab(index: number) {
  if (tabs.value.length <= 1) return;
  tabs.value.splice(index, 1);
  if (index < active.value || active.value >= tabs.value.length) active.value = Math.max(0, active.value - 1);
  if (index <= active.value || index === tabs.value.length) void switchTab(active.value);
}

function tabName(t: Tab): string {
  if (t.dir === null) return "Accueil";
  const parts = t.dir.split(/[\\/]/).filter(Boolean);
  return parts.at(-1) ?? t.dir;
}

// Les onglets ouverts sont gardés d'une ouverture à l'autre (confort seulement).
const TABS = "indexfiles.explorer.tabs";
watch(
  () => [tabs.value.map((t) => t.dir), active.value] as const,
  ([dirs, index]) => {
    if (measuring) return;
    try {
      localStorage.setItem(TABS, JSON.stringify({ dirs, active: index }));
    } catch {
      // Stockage indisponible.
    }
  },
  { deep: true },
);

function savedTabs(): { dirs: Array<string | null>; active: number } | null {
  try {
    const saved = JSON.parse(localStorage.getItem(TABS) ?? "null");
    if (saved && Array.isArray(saved.dirs) && saved.dirs.every((d: unknown) => d === null || typeof d === "string")) return saved;
  } catch {
    // Rien de lisible : un seul onglet.
  }
  return null;
}

// --- Presse-papiers de l'explorateur (jalon 11), relié à celui de Windows au
// jalon 18 (docs/jalon18.md, section 6). Copier/Couper écrivent les deux :
// l'interne et celui de Windows (CF_HDROP), qu'on colle dans l'Explorateur.
// Coller prend les fichiers du presse-papiers de Windows s'ils y ont été mis
// depuis (numéro de version `seq` différent : copiés ou coupés dans un autre
// programme), sinon l'interne. Un texte copié depuis (Ctrl+Maj+C) ne l'efface pas.
const clip = ref<{ paths: string[]; mode: TransferMode; seq: number | null } | null>(null);
const cutSet = computed(() => new Set(clip.value?.mode === "move" ? clip.value.paths : []));
/** Des fichiers dans le presse-papiers de Windows (relu à l'ouverture du menu). */
const winFiles = ref(false);
const canPaste = computed(() => !!clip.value || winFiles.value);
/** L'écriture en cours dans le presse-papiers de Windows : Coller l'attend. */
let clipWriting: Promise<void> = Promise.resolve();

function toClip(mode: TransferMode) {
  const paths = targets().map((e) => e.path);
  if (!paths.length) return;
  const entry: { paths: string[]; mode: TransferMode; seq: number | null } = { paths, mode, seq: null };
  clip.value = entry;
  const n = paths.length;
  const what = `${n} élément${n > 1 ? "s" : ""} ${mode === "copy" ? "copié" : "coupé"}${n > 1 ? "s" : ""}`;
  clipWriting = explorer.clipboardWrite(paths, mode).then(
    (seq) => {
      entry.seq = seq;
      say(`${what} : Ctrl+V pour coller, ici ou dans l'Explorateur de Windows.`);
    },
    async (e) => {
      // Windows refuse : le copier reste interne. La version notée est celle
      // d'avant, pour ne pas reprendre au Coller d'anciens fichiers de Windows.
      entry.seq = await explorer.clipboardState().then((s) => s.seq, () => null);
      say(`${what} dans Peyl seulement : ${e}`, true);
    },
  );
}

async function paste(dest = listing.value?.dir) {
  if (!dest || atHome.value) return say("Ouvre un dossier pour y coller.");
  await clipWriting;
  let failure: unknown = null;
  const win = await explorer.clipboardRead().catch((e) => ((failure = e), null));
  const internal = clip.value;
  if (win && win.paths.length && (!internal || win.seq !== internal.seq)) {
    // Copiés ou coupés ailleurs, après le dernier copier d'ici : ils l'emportent.
    clip.value = null;
    void startTransfer(win.paths, dest, win.mode);
    // Comme Windows : des fichiers coupés ne se collent qu'une fois.
    if (win.mode === "move") {
      winFiles.value = false;
      void explorer.clipboardClear(win.seq).catch(() => {});
    }
    return;
  }
  if (!internal) {
    if (failure) say(String(failure), true);
    return;
  }
  void startTransfer(internal.paths, dest, internal.mode);
  // Couper puis coller : une seule fois (les fichiers ont changé de place).
  if (internal.mode === "move") {
    clip.value = null;
    winFiles.value = false;
    if (internal.seq !== null) void explorer.clipboardClear(internal.seq).catch(() => {});
  }
}

// --- Transferts (jalon 11)
const transfers = ref<TransferView[]>([]);

async function startTransfer(sources: string[], dest: string, mode: TransferMode) {
  try {
    await explorer.transfer(sources, dest, mode);
  } catch (e) {
    say(String(e), true);
  }
}

function onTransferEvent(t: TransferView) {
  const i = transfers.value.findIndex((x) => x.id === t.id);
  if (i >= 0) transfers.value[i] = t;
  else transfers.value.push(t);
  if (t.state !== "done") return;
  // Le dossier visé est affiché : le relire en sélectionnant ce qui est arrivé.
  const shown = listing.value?.dir.toLowerCase();
  if (!atHome.value && shown && t.dest.toLowerCase() === shown && t.targets.length) {
    void load(listing.value!.dir, { push: false, select: t.targets[0] });
  }
  // Un succès sans histoire disparaît seul ; un problème reste affiché.
  if (!t.failures.length && !t.cancelled) {
    window.setTimeout(() => dismissTransfer(t.id), 4000);
  }
}

function dismissTransfer(id: number) {
  transfers.value = transfers.value.filter((t) => t.id !== id);
}

// --- Glisser-déposer (jalon 11)
function onDrag(index: number, e: DragEvent) {
  const entry = entries.value[index];
  if (!entry) return;
  const paths = selected.value.has(entry.path) ? targets().map((x) => x.path) : [entry.path];
  dnd.start(e, paths);
}

function onDrop(dest: string, e: DragEvent) {
  const sources = dnd.read(e);
  dnd.end();
  if (!sources.length || !dest) return;
  void startTransfer(sources, dest, dnd.mode(e, sources, dest));
}

// --- Sélection
function pick(index: number, mode: "single" | "toggle" | "range") {
  const entry = entries.value[index];
  if (!entry) return;
  if (mode === "toggle") {
    const next = new Set(selected.value);
    if (next.has(entry.path)) next.delete(entry.path);
    else next.add(entry.path);
    selected.value = next;
    anchor = index;
  } else if (mode === "range" && anchor >= 0) {
    const [a, b] = anchor < index ? [anchor, index] : [index, anchor];
    selected.value = new Set(entries.value.slice(a, b + 1).map((e) => e.path));
  } else {
    selected.value = new Set([entry.path]);
    anchor = index;
  }
  cursor.value = index;
}

function move(delta: number, extend: boolean) {
  const n = entries.value.length;
  if (n === 0) return;
  const next = Math.max(0, Math.min(n - 1, (cursor.value < 0 ? -1 : cursor.value) + delta));
  pick(next, extend ? "range" : "single");
}

/** Colonnes de la vue (la grille en a plusieurs ; la liste, une). */
const columns = () => (isGrid.value ? (pane.value?.columns?.() ?? 1) : 1);

/** Les chemins visés par une action : la sélection, sinon le curseur. */
function targets(): EntryView[] {
  const chosen = entries.value.filter((e) => selected.value.has(e.path));
  if (chosen.length) return chosen;
  return current.value ? [current.value] : [];
}

// --- Actions
async function openEntry(entry: EntryView | null, revealIt = false, at: At | null = null) {
  if (!entry) return;
  if (!entry.valid) return say("ce nom n'est pas de l'Unicode valide : impossible de l'ouvrir d'ici", true);
  if (entry.dir && !revealIt) return void load(entry.path);
  try {
    await explorer.open(entry.path, revealIt, at);
  } catch (e) {
    say(String(e), true);
  }
}

function startRename() {
  const entry = current.value;
  if (!entry || !entry.valid) return;
  selected.value = new Set([entry.path]);
  renaming.value = entry.path;
}

async function rename(path: string, name: string) {
  renaming.value = null;
  const entry = entries.value.find((e) => e.path === path);
  if (!entry || name.trim() === entry.name) return;
  try {
    const renamed = await explorer.rename(path, name);
    await load(listing.value!.dir, { push: false, select: renamed });
  } catch (e) {
    say(String(e), true);
  }
}

async function newFolder() {
  if (!listing.value || atHome.value) return;
  try {
    const path = await explorer.newFolder(listing.value.dir);
    await load(listing.value.dir, { push: false, select: path });
    renaming.value = path;
  } catch (e) {
    say(String(e), true);
  }
}

// Corbeille : toujours après confirmation, jamais de suppression définitive.
const confirming = ref<EntryView[] | null>(null);
const confirmButton = ref<HTMLButtonElement | null>(null);

function askRecycle() {
  const chosen = targets();
  if (!chosen.length) return;
  confirming.value = chosen;
  void nextTick(() => confirmButton.value?.focus());
}

async function recycle() {
  const chosen = confirming.value;
  confirming.value = null;
  if (!chosen) return;
  const dir = listing.value?.dir;
  try {
    await explorer.recycle(chosen.map((e) => e.path));
  } catch (e) {
    say(String(e), true);
    return;
  }
  say(`${chosen.length} élément${chosen.length > 1 ? "s" : ""} envoyé${chosen.length > 1 ? "s" : ""} à la Corbeille.`);
  // Pendant l'envoi (parfois long), on a pu aller ailleurs (accueil, autre
  // onglet) : ne relire que si le même dossier est toujours affiché.
  if (!dir || atHome.value || listing.value?.dir !== dir) return;
  const index = cursor.value;
  try {
    await load(dir, { push: false });
  } catch {
    return;
  }
  selected.value = new Set();
  cursor.value = Math.min(index, entries.value.length - 1);
  if (cursor.value >= 0) selected.value = new Set([entries.value[cursor.value].path]);
}

async function copyPaths() {
  const paths = targets().map((e) => e.path);
  if (!paths.length && listing.value) paths.push(listing.value.dir);
  if (!paths.length) return;
  try {
    await navigator.clipboard.writeText(paths.join("\r\n"));
    say(paths.length > 1 ? `${paths.length} chemins copiés.` : "Chemin copié.");
  } catch {
    say("le presse-papiers a refusé la copie", true);
  }
}

function sortBy(key: SortBy) {
  if (options.sort === key) options.descending = !options.descending;
  else {
    options.sort = key;
    options.descending = key === "modified" || key === "size";
  }
  refresh();
}

function setSort(value: string) {
  const [key, dir] = value.split(":") as [SortBy, string];
  options.sort = key;
  options.descending = dir === "desc";
  refresh();
}

function toggleHidden() {
  options.showHidden = !options.showHidden;
  refresh();
}

// --- Accueil : épingler un dossier (jalon 14)
const pinned = (path: string) => (homeView.value?.courses ?? []).some((c) => norm(c.path) === norm(path));

async function togglePin(entry: EntryView | null) {
  const view = homeView.value;
  if (!entry || !entry.dir || !view) return;
  const config = homeConfig(view);
  if (pinned(entry.path)) {
    config.courses = config.courses.filter((c) => norm(c.path) !== norm(entry.path));
  } else {
    config.courses.push({ path: entry.path, label: null, color: null });
  }
  try {
    homeView.value = await home.save(config);
    say(pinned(entry.path) ? `« ${entry.name} » est sur l'accueil.` : `« ${entry.name} » n'est plus sur l'accueil.`);
  } catch (e) {
    say(String(e), true);
  }
}

// --- Favoris (jalon 25, maquette A) : en tête de la colonne de gauche,
// enregistrés par l'application dans `<données>\favoris.json`.
const favList = ref<FavoriteView[]>([]);
const favPaths = computed(() => favList.value.map((f) => f.path));
const favRows = computed(() => {
  const courses = homeView.value?.courses ?? [];
  const places = homeView.value?.places ?? [];
  const here = listing.value && !atHome.value ? fav.key(listing.value.dir) : null;
  return favList.value.map((f) => ({
    ...f,
    // Un dossier de l'accès direct garde son nom de l'accueil (« Downloads » → « Téléchargements »).
    name: places.find((p) => fav.key(p.path) === fav.key(f.path))?.name ?? f.name,
    color: fav.colorOf(f.path, courses),
    current: here !== null && fav.key(f.path) === here,
  }));
});
const isFavorite = computed(() => !!listing.value && !atHome.value && fav.has(favPaths.value, listing.value.dir));

async function loadFavorites() {
  try {
    favList.value = await favorites.get();
  } catch (e) {
    say(String(e), true);
  }
}

// Les changements passent l'un après l'autre, chacun calculé sur la liste
// laissée par le précédent : deux étoiles cliquées vite ne s'écrasent pas.
let favQueue: Promise<unknown> = Promise.resolve();

function saveFavorites(change: (paths: string[]) => string[]): Promise<boolean> {
  const turn = favQueue.then(async () => {
    try {
      favList.value = await favorites.save(change(favPaths.value));
      return true;
    } catch (e) {
      say(`Favoris non enregistrés : ${e}`, true);
      return false;
    }
  });
  favQueue = turn;
  return turn;
}

async function toggleFavorite(path: string, name: string) {
  let adding = false;
  const saved = await saveFavorites((paths) => {
    adding = !fav.has(paths, path);
    return fav.toggle(paths, path);
  });
  if (saved) {
    say(adding ? `« ${name} » est dans les favoris.` : `« ${name} » n'est plus dans les favoris.`);
  }
}

function toggleHereFavorite() {
  const l = listing.value;
  if (!l || atHome.value) return;
  void toggleFavorite(l.dir, l.crumbs.at(-1)?.name ?? l.dir);
}

function unfavorite(path: string) {
  const f = favList.value.find((x) => fav.key(x.path) === fav.key(path));
  void toggleFavorite(path, f?.name ?? path);
}

function reorderFavorites(from: number, to: number) {
  void saveFavorites((paths) => fav.move(paths, from, to));
}

/** Ctrl+1 à Ctrl+9 : le favori de ce rang. */
function goFavorite(digit: string): boolean {
  const path = fav.byDigit(favPaths.value, digit);
  if (!path) return false;
  query.value = "";
  go(path);
  return true;
}

// --- Menu contextuel (le menu de WebView2 n'a rien d'utile ici)
/** `entry` : l'élément visé ; `null` : le fond (le dossier affiché). */
const menu = ref<{ x: number; y: number; entry: EntryView | null } | null>(null);

function openMenu(index: number, x: number, y: number) {
  const entry = entries.value[index] ?? null;
  if (entry && !selected.value.has(entry.path)) pick(index, "single");
  else if (entry) cursor.value = index;
  const height = entry ? 400 : 150;
  menu.value = { x: Math.min(x, window.innerWidth - 330), y: Math.min(y, window.innerHeight - height), entry };
  // Jalon 18 : « Coller » aussi pour des fichiers copiés dans un autre programme.
  void explorer.clipboardState().then((s) => (winFiles.value = s.hasFiles), () => {});
  // Jalon 16 : Norl et la page d'origine, pour un fichier seul.
  menuWeb.value = null;
  if (entry && !entry.dir && selected.value.size <= 1) {
    const path = entry.path;
    void web
      .info(path)
      .then((info) => {
        if (menu.value?.entry?.path === path) menuWeb.value = info;
      })
      .catch(() => {});
  }
}

const menuWeb = ref<WebInfo | null>(null);
const menuOrigin = computed(() => menuWeb.value?.origin?.pageUrl ?? menuWeb.value?.origin?.fileUrl ?? null);

/** Coller depuis le menu : dans le dossier visé, sinon dans le dossier affiché. */
function pasteFromMenu(entry: EntryView | null) {
  void paste(entry?.dir ? entry.path : listing.value?.dir);
}

/** L'élément visé est lu **avant** de fermer le menu : l'action le reçoit. */
function menuAction(action: (entry: EntryView | null) => void) {
  const entry = menu.value?.entry ?? null;
  menu.value = null;
  action(entry);
}

// --- Barre d'adresse (Ctrl+L, ou clic sur le titre)
function editAddress() {
  address.value = listing.value && !atHome.value ? listing.value.dir : "";
  editingAddress.value = true;
  void nextTick(() => {
    addressInput.value?.focus();
    addressInput.value?.select();
  });
}

function onAddressKey(e: KeyboardEvent) {
  e.stopPropagation();
  if (e.key === "Enter") {
    e.preventDefault();
    editingAddress.value = false;
    if (address.value.trim()) void load(address.value);
  } else if (e.key === "Escape") {
    e.preventDefault();
    editingAddress.value = false;
  }
}

// --- Recherche dans le dossier affiché (sur l'accueil : tout l'index)
const query = ref("");
const result = ref<ExplorerSearch | null>(null);
const pendingError = ref<string | null>(null);
const snippets = reactive(new Map<number, Snippet>());
const hitCursor = ref(0);
let searchSeq = 0;
let searchTimer: number | undefined;
const SNIPPET_BATCH = 8;

const searching = computed(() => query.value.trim().length > 0);
const resultItems = computed<Hit[]>(() => [...(result.value?.names ?? []), ...(result.value?.hits ?? [])]);

watch(query, (text) => {
  window.clearTimeout(searchTimer);
  if (!text.trim()) {
    ++searchSeq;
    result.value = null;
    pendingError.value = null;
    snippets.clear();
    return;
  }
  // Une courte pause de la frappe : la recherche par nom parcourt tous les
  // chemins de l'index.
  searchTimer = window.setTimeout(() => void runSearch(text), 120);
});

async function runSearch(text: string) {
  const mine = ++searchSeq;
  const dir = atHome.value ? "" : (listing.value?.dir ?? "");
  const r = await explorer.search(mine, text, dir);
  if (mine !== searchSeq) return;
  if (r.error && result.value && resultItems.value.length > 0) {
    pendingError.value = r.error;
    return;
  }
  pendingError.value = null;
  result.value = r;
  hitCursor.value = 0;
  snippets.clear();
  const docs = r.hits.map((h) => h.doc);
  for (let i = 0; i < docs.length; i += SNIPPET_BATCH) {
    const batch = await explorer.snippets(mine, docs.slice(i, i + SNIPPET_BATCH));
    if (mine !== searchSeq) return;
    for (const s of batch) snippets.set(s.doc, s);
  }
}

async function openHit(index: number, inFolder: boolean) {
  const hit = resultItems.value[index];
  if (!hit) return;
  if (inFolder) {
    query.value = "";
    return reveal(hit.path);
  }
  // Jalon 17 : un dossier trouvé par son nom s'ouvre ici même.
  if (hit.isDir) {
    query.value = "";
    return go(hit.path);
  }
  try {
    await explorer.open(hit.path, false, atOf(hit));
  } catch (e) {
    say(String(e), true);
  }
}

function onSearchKey(e: KeyboardEvent) {
  e.stopPropagation();
  const n = resultItems.value.length;
  switch (e.key) {
    case "ArrowDown":
      e.preventDefault();
      hitCursor.value = Math.min(n - 1, hitCursor.value + 1);
      break;
    case "ArrowUp":
      e.preventDefault();
      hitCursor.value = Math.max(0, hitCursor.value - 1);
      break;
    case "Enter":
      e.preventDefault();
      void openHit(hitCursor.value, e.ctrlKey);
      break;
    case "Escape":
      e.preventDefault();
      if (query.value) query.value = "";
      else searchInput.value?.blur();
      break;
  }
}

// --- Aperçu en grand (jalon 14)
function openViewer() {
  if (!current.value || !previews.value.full) return;
  viewing.value = true;
}

function onViewerOpen(page: number | null) {
  viewing.value = false;
  void openEntry(current.value, false, page ? { page, line: null } : null);
}

const viewerPosition = computed(() =>
  entries.value.length ? `${cursor.value + 1} sur ${entries.value.length.toLocaleString("fr-FR")}` : "",
);

// --- Clavier
let typed = "";
let typedAt = 0;

function onKey(e: KeyboardEvent) {
  if (viewing.value) return;
  if (confirming.value) {
    if (e.key === "Escape") {
      e.preventDefault();
      confirming.value = null;
    }
    return;
  }
  if (menu.value && e.key === "Escape") {
    e.preventDefault();
    menu.value = null;
    return;
  }
  // Jalon 25 : Ctrl+1 à Ctrl+9 vont au favori de ce rang, de partout (même
  // depuis la barre de recherche).
  if (e.ctrlKey && !e.altKey && !e.shiftKey && /^[1-9]$/.test(e.key) && goFavorite(e.key)) {
    e.preventDefault();
    return;
  }
  const target = e.target as HTMLElement | null;
  if (target && ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName)) return;
  const ctrl = e.ctrlKey;
  const k = e.key;
  // Pendant une recherche, le clavier agit sur les résultats, jamais sur des
  // fichiers qu'on ne voit pas.
  if (searching.value) {
    if (["ArrowDown", "ArrowUp", "Enter", "Escape"].includes(k)) onSearchKey(e);
    else if ((ctrl && (k === "f" || k === "F")) || k === "F3") {
      e.preventDefault();
      searchInput.value?.focus();
    }
    return;
  }
  const handled = (() => {
    if (e.altKey && k === "ArrowLeft") return goBack(), true;
    if (e.altKey && k === "ArrowRight") return goForward(), true;
    if (e.altKey && k === "ArrowUp") return goUp(), true;
    if (e.altKey && k === "Home") return openHome(), true;
    if (e.altKey && (k === "d" || k === "D")) return editAddress(), true;
    if (e.altKey) return false;
    if (ctrl && (k === "t" || k === "T")) return newTab(tab.value?.dir ?? null), true;
    if (ctrl && (k === "w" || k === "W")) return closeTab(active.value), true;
    if (ctrl && k === "Tab") {
      const n = tabs.value.length;
      return void switchTab((active.value + (e.shiftKey ? n - 1 : 1)) % n), true;
    }
    if (ctrl && (k === "l" || k === "L")) return editAddress(), true;
    if ((ctrl && (k === "f" || k === "F")) || k === "F3") return searchInput.value?.focus(), true;
    if (k === "F5") return refresh(), true;
    // L'accueil n'a pas de fichiers : le reste du clavier ne s'y applique pas.
    if (atHome.value) return false;
    if (ctrl && e.shiftKey && (k === "N" || k === "n")) return void newFolder(), true;
    if (ctrl && e.shiftKey && (k === "C" || k === "c")) return void copyPaths(), true;
    // Du texte est sélectionné : Ctrl+C le copie, comme partout.
    if (ctrl && (k === "c" || k === "C") && window.getSelection()?.toString()) return false;
    if (ctrl && (k === "c" || k === "C")) return toClip("copy"), true;
    if (ctrl && (k === "x" || k === "X")) return toClip("move"), true;
    if (ctrl && (k === "v" || k === "V")) return void paste(), true;
    if (ctrl && (k === "h" || k === "H")) return toggleHidden(), true;
    if (ctrl && (k === "a" || k === "A")) {
      selected.value = new Set(entries.value.map((x) => x.path));
      return true;
    }
    const cols = columns();
    const grid = isGrid.value;
    // Jalon 23 : une grille groupée a des rangées incomplètes ; elle dit
    // elle-même quelle tuile est au-dessus ou au-dessous.
    const vertical = (rows: number) => {
      const at = Math.max(0, cursor.value);
      const to = grid && pane.value?.vertical ? pane.value.vertical(at, rows) : at + rows * cols;
      move(to - at, e.shiftKey);
    };
    switch (k) {
      case "ArrowDown":
        return vertical(1), true;
      case "ArrowUp":
        return vertical(-1), true;
      case "ArrowRight":
        return grid ? (move(1, e.shiftKey), true) : false;
      case "ArrowLeft":
        return grid ? (move(-1, e.shiftKey), true) : false;
      case "PageDown":
        return grid ? vertical(3) : move(15, e.shiftKey), true;
      case "PageUp":
        return grid ? vertical(-3) : move(-15, e.shiftKey), true;
      case "Home":
        return move(-entries.value.length, e.shiftKey), true;
      case "End":
        return move(entries.value.length, e.shiftKey), true;
      case "Enter":
        return void openEntry(current.value, ctrl), true;
      case " ":
        return openViewer(), true;
      case "Backspace":
        return goBack(), true;
      case "F2":
        return startRename(), true;
      case "Delete":
        return askRecycle(), true;
      case "Escape":
        selected.value = new Set();
        return true;
    }
    // Saisie au vol : taper « td » va au premier nom qui commence par « td ».
    if (!ctrl && k.length === 1) {
      const now = Date.now();
      typed = now - typedAt > 800 ? k.toLowerCase() : typed + k.toLowerCase();
      typedAt = now;
      const start = typed.length === 1 ? cursor.value + 1 : cursor.value;
      const n = entries.value.length;
      for (let step = 0; step < n; step++) {
        const i = (Math.max(0, start) + step) % n;
        if (entries.value[i].name.toLowerCase().startsWith(typed)) {
          pick(i, "single");
          break;
        }
      }
      return true;
    }
    return false;
  })();
  if (handled) e.preventDefault();
}

function onDocMouseDown(e: MouseEvent) {
  if (menu.value && !(e.target as HTMLElement).closest(".menu")) menu.value = null;
}

// --- Démarrage
const unlisten: Array<() => void> = [];
let changeTimer = 0;
let lastRefresh = 0;
// Jalon 25 : les favoris aussi (un dossier absent a pu revenir : clé rebranchée).
const onFocus = () => void Promise.all([readPreviews(), loadFavorites()]);

onMounted(async () => {
  const perfReady = startPerf().then((m) => {
    if (m.view) {
      measuring = true;
      viewMode.value = m.view;
    }
    if (!m.scroll) return;
    // Mesure (INDEXFILES_PERF=defile) : défiler la vue, une fois chargée.
    setTimeout(() => {
      const el = document.querySelector<HTMLElement>(".grid, .list .body");
      if (el) void scrollTest(el);
    }, 4000);
  });
  window.addEventListener("keydown", onKey);
  window.addEventListener("mousedown", onDocMouseDown);
  window.addEventListener("contextmenu", (e) => e.preventDefault());
  window.addEventListener("focus", onFocus);
  unlisten.push(await onStatus((s) => (status.value = s)));
  // Déjà ouvert, et appelé depuis la fenêtre de recherche (Ctrl+E) : un
  // nouvel onglet, pour ne pas perdre le dossier en cours.
  unlisten.push(await onExplore((path) => focusTab(path)));
  unlisten.push(await onExploreHome(focusHome));
  unlisten.push(await onTransfer(onTransferEvent));
  void pollProgress();
  unlisten.push(
    await onDirChanged((dir) => {
      if (atHome.value || dir !== listing.value?.dir || renaming.value) return;
      // Jalon 16 : au plus une relecture par seconde pendant une rafale de
      // changements (un téléchargement qui écrit sans cesse dans le dossier).
      // Le minuteur en cours n'est pas repoussé : sinon, une rafale continue
      // n'afficherait jamais rien.
      if (changeTimer) return;
      changeTimer = window.setTimeout(
        () => {
          changeTimer = 0;
          lastRefresh = Date.now();
          void refresh();
        },
        Math.max(150, lastRefresh + 1000 - Date.now()),
      );
    }),
  );
  const [target, s] = await Promise.all([explorer.target(), api.status(), readPreviews(), perfReady]);
  status.value = s;
  await Promise.all([loadHome(), loadFavorites()]);
  // Jalon 25 : l'accueil seul, plus l'onglet demandé (Ctrl+E, --explorer).
  // Avec le réglage « Rouvrir les onglets », ceux de la dernière fois (ils
  // sont toujours enregistrés : activer le réglage les retrouve).
  const saved = measuring || !restoreTabs ? null : savedTabs();
  tabs.value = (saved?.dirs.length ? saved.dirs : [null]).map(makeTab);
  active.value = Math.min(saved?.active ?? 0, Math.max(0, tabs.value.length - 1));
  if (target) {
    // `--explorer --home` : l'onglet Accueil existant, sinon un nouveau.
    const i =
      target.kind === "home"
        ? tabs.value.findIndex((t) => t.dir === null)
        : tabs.value.findIndex((t) => t.dir !== null && t.dir.toLowerCase() === target.path.toLowerCase());
    if (i >= 0) active.value = i;
    else {
      tabs.value.push(makeTab(target.kind === "home" ? null : target.path));
      active.value = tabs.value.length - 1;
    }
  }
  const t = tab.value;
  if (t && t.dir !== null) {
    await load(t.dir, { push: false });
    // Un dossier de la dernière fois a disparu : l'onglet repart de l'accueil.
    if (!listing.value) {
      t.dir = "";
      openHome(false);
    }
  }
});

onUnmounted(() => {
  window.clearTimeout(progressTimer);
  unlisten.forEach((f) => f());
  window.removeEventListener("keydown", onKey);
  window.removeEventListener("mousedown", onDocMouseDown);
  window.removeEventListener("focus", onFocus);
});

// --- Titre et barre d'état
const title = computed(() => (atHome.value ? (binOpen.value ? "Corbeille" : "Accueil") : (listing.value?.crumbs.at(-1)?.name ?? "")));

/** Les mentions de la barre d'état, affichées côte à côte (comme Windows). */
const statusParts = computed<string[]>(() => {
  const l = listing.value;
  if (atHome.value || !l) return [];
  const parts = [`${l.entries.length.toLocaleString("fr-FR")} élément${l.entries.length > 1 ? "s" : ""}`];
  const chosen = entries.value.filter((e) => selected.value.has(e.path));
  if (chosen.length > 1) {
    const bytes = chosen.reduce((sum, e) => sum + (e.dir ? 0 : e.size), 0);
    parts.push(`${chosen.length} sélectionnés (${size(bytes)})`);
  } else if (chosen.length === 1) {
    parts.push(chosen[0].name);
  }
  if (l.hidden) parts.push(`${l.hidden} caché${l.hidden > 1 ? "s" : ""} (Ctrl+H)`);
  if (l.unreadable) parts.push(`${l.unreadable} illisible${l.unreadable > 1 ? "s" : ""}`);
  if (l.truncated) parts.push(`${l.truncated.toLocaleString("fr-FR")} non affichés`);
  return parts;
});

// L'index au second plan (jalon 13) : une courte mention, cliquable.
const indexLine = computed(() => {
  const s = status.value;
  if (!s) return "";
  switch (s.phase) {
    case "noFolder":
      return "Choisir un dossier à indexer";
    case "indexing":
      return `Indexation… ${s.docs.toLocaleString("fr-FR")}`;
    case "watching":
      return "Index à jour";
    case "readOnly":
      return "Index en lecture seule";
    case "error":
      return "Index en erreur";
  }
  return "";
});

const indexTitle = computed(() => {
  const s = status.value;
  if (!s) return "";
  if (s.phase === "noFolder") return "La recherche dans le contenu des fichiers demande un dossier indexé.";
  const n = `${s.docs.toLocaleString("fr-FR")} document${s.docs > 1 ? "s" : ""} indexé${s.docs > 1 ? "s" : ""}`;
  const where = s.roots.length ? ` dans ${s.roots.join(", ")}` : "";
  return [`${n}${where}`, s.message].filter(Boolean).join("\n") + "\nCliquer pour ouvrir les réglages.";
});

const searchPlaceholder = computed(() => {
  if (status.value?.phase === "noFolder") return "Rechercher (sans index)";
  if (atHome.value) return "Rechercher un fichier, un passage…";
  return listing.value?.searchable ? "Rechercher dans ce dossier" : "Rechercher dans les dossiers indexés";
});

const sortValue = computed(() => `${options.sort}:${options.descending ? "desc" : "asc"}`);
</script>

<template>
  <div class="explorer" :style="subject ? { '--subject': subject.color } : undefined">
    <nav v-if="tabs.length > 1" class="tabs" role="tablist" aria-label="Onglets">
      <div
        v-for="(t, i) in tabs"
        :key="t.id"
        class="tab"
        role="tab"
        :class="{ on: i === active }"
        :aria-selected="i === active"
        :title="t.dir ?? 'Accueil'"
        @mousedown.left="switchTab(i)"
        @auxclick.prevent="$event.button === 1 && closeTab(i)"
        @mousedown.middle.prevent
        @dragover="t.dir && dnd.over($event, t.dir)"
        @drop.prevent="t.dir && onDrop(t.dir, $event)"
      >
        <span class="tab-name">{{ tabName(t) }}</span>
        <button class="tab-close" title="Fermer l'onglet (Ctrl+W)" aria-label="Fermer l'onglet" @mousedown.stop @click="closeTab(i)">
          <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3 3 9" /></svg>
        </button>
      </div>
      <button class="tab-new" title="Nouvel onglet (Ctrl+T)" aria-label="Nouvel onglet" @click="newTab(tab?.dir ?? null)">
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M6 2v8M2 6h8" /></svg>
      </button>
    </nav>

    <header class="top">
      <div class="nav">
        <button class="icon" title="Précédent (Alt+←)" aria-label="Précédent" :disabled="!canBack" @click="goBack">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M16 10H4.5M9 5 4 10l5 5" /></svg>
        </button>
        <button class="icon" title="Suivant (Alt+→)" aria-label="Suivant" :disabled="!canForward" @click="goForward">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M4 10h11.5M11 5l5 5-5 5" /></svg>
        </button>
        <button class="icon" title="Dossier parent (Alt+↑)" aria-label="Dossier parent" :disabled="atHome" @click="goUp">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M10 16V4.5M5 9l5-5 5 5" /></svg>
        </button>
      </div>

      <div class="title" :class="{ editing: editingAddress }">
        <input
          v-if="editingAddress"
          ref="addressInput"
          v-model="address"
          class="address-input"
          spellcheck="false"
          placeholder="Chemin d'un dossier (D:\…)"
          aria-label="Adresse"
          @keydown="onAddressKey"
          @blur="editingAddress = false"
        />
        <button v-else class="title-button" title="Saisir un chemin (Ctrl+L)" @click="editAddress">
          <span v-if="!atHome" class="subject-dot" aria-hidden="true"></span>
          <h1>{{ title }}</h1>
          <span v-if="loading" class="pulse" aria-hidden="true"></span>
        </button>
        <!-- Jalon 25 : ajoute ou retire le dossier affiché des favoris. -->
        <button
          v-if="!editingAddress && !atHome && listing"
          class="icon fav-star"
          :class="{ on: isFavorite }"
          :title="isFavorite ? 'Retirer des favoris' : 'Ajouter aux favoris'"
          :aria-label="isFavorite ? 'Retirer des favoris' : 'Ajouter aux favoris'"
          :aria-pressed="isFavorite"
          @click="toggleHereFavorite"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 1.8l1.9 3.9 4.3.6-3.1 3 .7 4.3L8 11.6l-3.8 2 .7-4.3-3.1-3 4.3-.6z" /></svg>
        </button>
      </div>

      <label class="search" :class="{ off: status?.phase === 'noFolder' }">
        <svg class="lens" viewBox="0 0 20 20" aria-hidden="true">
          <circle cx="8.5" cy="8.5" r="5.5" />
          <path d="m12.6 12.6 4.4 4.4" />
        </svg>
        <input
          ref="searchInput"
          v-model="query"
          type="text"
          spellcheck="false"
          autocomplete="off"
          :placeholder="searchPlaceholder"
          aria-label="Recherche"
          @keydown="onSearchKey"
        />
        <kbd v-if="!query" class="search-key">Ctrl F</kbd>
      </label>

      <div class="actions">
        <template v-if="!atHome">
          <button class="tool" title="Nouveau dossier (Ctrl+Maj+N)" @click="newFolder">
            <svg viewBox="0 0 20 20" aria-hidden="true">
              <path d="M2.5 5.5A1.5 1.5 0 0 1 4 4h3.6l1.6 1.8H16a1.5 1.5 0 0 1 1.5 1.5v7.2A1.5 1.5 0 0 1 16 16H4a1.5 1.5 0 0 1-1.5-1.5zM10 8.5v5M7.5 11h5" />
            </svg>
            <span>Nouveau dossier</span>
          </button>
          <div class="seg" role="group" aria-label="Affichage">
            <button :class="{ on: view === 'large' }" :aria-pressed="view === 'large'" title="Grandes vignettes" aria-label="Grandes vignettes" @click="setView('large')">
              <svg viewBox="0 0 20 20" aria-hidden="true"><rect x="3" y="3" width="6" height="6" rx="1" /><rect x="11" y="3" width="6" height="6" rx="1" /><rect x="3" y="11" width="6" height="6" rx="1" /><rect x="11" y="11" width="6" height="6" rx="1" /></svg>
            </button>
            <button :class="{ on: view === 'small' }" :aria-pressed="view === 'small'" title="Petites vignettes" aria-label="Petites vignettes" @click="setView('small')">
              <svg viewBox="0 0 20 20" aria-hidden="true"><rect x="3" y="3" width="4" height="4" /><rect x="8" y="3" width="4" height="4" /><rect x="13" y="3" width="4" height="4" /><rect x="3" y="8" width="4" height="4" /><rect x="8" y="8" width="4" height="4" /><rect x="13" y="8" width="4" height="4" /><rect x="3" y="13" width="4" height="4" /><rect x="8" y="13" width="4" height="4" /><rect x="13" y="13" width="4" height="4" /></svg>
            </button>
            <button :class="{ on: view === 'compact' }" :aria-pressed="view === 'compact'" title="Vue compacte, sans aperçu : beaucoup de fichiers d'un coup" aria-label="Vue compacte" @click="setView('compact')">
              <svg viewBox="0 0 20 20" aria-hidden="true"><rect x="2.5" y="4" width="2.5" height="2.5" /><rect x="6.5" y="4.5" width="4" height="1.5" /><rect x="12" y="4" width="2.5" height="2.5" /><rect x="15.5" y="4.5" width="2.5" height="1.5" /><rect x="2.5" y="8.75" width="2.5" height="2.5" /><rect x="6.5" y="9.25" width="4" height="1.5" /><rect x="12" y="8.75" width="2.5" height="2.5" /><rect x="15.5" y="9.25" width="2.5" height="1.5" /><rect x="2.5" y="13.5" width="2.5" height="2.5" /><rect x="6.5" y="14" width="4" height="1.5" /><rect x="12" y="13.5" width="2.5" height="2.5" /><rect x="15.5" y="14" width="2.5" height="1.5" /></svg>
            </button>
            <button :class="{ on: view === 'list' }" :aria-pressed="view === 'list'" title="Liste détaillée" aria-label="Liste détaillée" @click="setView('list')">
              <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M4 5h12M4 10h12M4 15h12" /></svg>
            </button>
          </div>
          <!-- Jalon 22 : rangé par date, en groupes ou en frise ; jalon 23 : aussi en vignettes. Retenu pour ce dossier. -->
          <div class="seg" role="group" aria-label="Rangement par date">
            <button :class="{ on: view === 'date' }" :aria-pressed="view === 'date'" title="Par date : Aujourd'hui, Hier, Semaine dernière…" aria-label="Par date" @click="setView('date')">
              <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M3 4.5h6M6 8h11M6 11h11M3 14.5h6M6 17.5h11" /></svg>
            </button>
            <button :class="{ on: view === 'journal' }" :aria-pressed="view === 'journal'" title="Journal : une frise, jour par jour" aria-label="Journal" @click="setView('journal')">
              <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M6 2.5v15M9.5 5h7.5M9.5 12h7.5" /><circle cx="6" cy="5" r="1.8" /><circle cx="6" cy="12" r="1.8" /></svg>
            </button>
            <button :class="{ on: view === 'dategrid' }" :aria-pressed="view === 'dategrid'" title="Par date, en vignettes" aria-label="Par date, en vignettes" @click="setView('dategrid')">
              <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M3 3.5h6" /><rect x="3" y="6" width="4" height="4" /><rect x="8.5" y="6" width="4" height="4" /><rect x="14" y="6" width="3" height="4" /><path d="M3 12.5h6" /><rect x="3" y="14.5" width="4" height="3" /></svg>
            </button>
          </div>
          <!-- Jalon 23 : la date qui range (arrivée sur ce disque, ou dernière modification). -->
          <label v-if="groupMode" class="sort">
            <span class="visually-hidden">Ranger selon</span>
            <select :value="basis" aria-label="Ranger selon" title="La date qui range les fichiers" @change="setBasis(($event.target as HTMLSelectElement).value as DateBasis)">
              <option value="arrival">Arrivée</option>
              <option value="modified">Modification</option>
            </select>
          </label>
          <label v-if="isGrid && !groupMode" class="sort">
            <span class="visually-hidden">Trier par</span>
            <select :value="sortValue" aria-label="Trier par" @change="setSort(($event.target as HTMLSelectElement).value)">
              <option value="name:asc">Nom</option>
              <option value="modified:desc">Plus récents</option>
              <option value="modified:asc">Plus anciens</option>
              <option value="size:desc">Plus gros</option>
              <option value="kind:asc">Type</option>
            </select>
          </label>
          <button
            class="icon"
            title="Aperçu en grand (Espace)"
            aria-label="Aperçu en grand"
            :disabled="!current || !previews.full"
            @click="openViewer"
          >
            <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M2.5 10s2.7-5 7.5-5 7.5 5 7.5 5-2.7 5-7.5 5-7.5-5-7.5-5z" /><circle cx="10" cy="10" r="2.2" /></svg>
          </button>
        </template>
        <button class="icon" title="Réglages" aria-label="Réglages" @click="openSettings()">
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <circle cx="10" cy="10" r="2.6" />
            <path d="M10 2.5v2M10 15.5v2M17.5 10h-2M4.5 10h-2M15.3 4.7l-1.4 1.4M6.1 13.9l-1.4 1.4M15.3 15.3l-1.4-1.4M6.1 6.1 4.7 4.7" />
          </svg>
        </button>
      </div>
    </header>

    <div class="main">
      <RecycleBin v-if="atHome && binOpen && !searching" @close="binOpen = false" @reveal="reveal" @say="say" />
      <Home
        v-else-if="atHome && !searching"
        :view="homeView"
        :thumbnails="previews.thumbnails"
        @go="go"
        @reveal="reveal"
        @open-tab="(p) => newTab(p, false)"
        @drop="onDrop"
        @changed="(v) => (homeView = v)"
        @say="say"
        @bin="binOpen = true"
        @select="showSelected"
      />
      <div v-else class="panel">
        <Steps
          v-if="!atHome && listing"
          :crumbs="listing.crumbs"
          :subject-from="subjectFrom"
          :places="homeView?.places ?? []"
          :drives="homeView?.drives ?? []"
          :show-hidden="options.showHidden"
          :favorites="favRows"
          @go="go"
          @reorder="reorderFavorites"
          @unfavorite="unfavorite"
          @home="openHome()"
          @drop="onDrop"
          @open-tab="(p) => newTab(p, false)"
        />
        <SearchResults
          v-if="searching"
          :response="result"
          :snippets="snippets"
          :cursor="hitCursor"
          :pending="pendingError"
          @pick="(i) => (hitCursor = i)"
          @open="(i) => openHit(i, false)"
          @show="(i) => openHit(i, true)"
        />
        <Grid
          v-else-if="isGrid"
          ref="pane"
          :entries="entries"
          :loaded="!!listing"
          :selected="selected"
          :cursor="cursor"
          :renaming="renaming"
          :cut="cutSet"
          :dir="listing?.dir ?? ''"
          :tiles="view === 'dategrid' ? 'small' : (view as 'large' | 'small' | 'compact')"
          :thumbnails="previews.thumbnails"
          :layout="view === 'dategrid' ? grouped : null"
          :basis="basis"
          :now="now"
          @collapse="toggleCollapse"
          @expand="toggleExpand"
          @pick="pick"
          @drag="onDrag"
          @drop="onDrop"
          @open-tab="(i) => entries[i] && newTab(entries[i].path, false)"
          @open="(i) => openEntry(entries[i] ?? null)"
          @menu="openMenu"
          @rename="rename"
          @cancel-rename="renaming = null"
        />
        <FileList
          v-else
          ref="pane"
          :entries="entries"
          :loaded="!!listing"
          :selected="selected"
          :cursor="cursor"
          :renaming="renaming"
          :layout="grouped"
          :group-mode="groupMode"
          :basis="basis"
          :now="now"
          :sort="options.sort"
          :descending="options.descending"
          :cut="cutSet"
          :dir="listing?.dir ?? ''"
          @pick="pick"
          @drag="onDrag"
          @drop="onDrop"
          @open-tab="(i) => entries[i] && newTab(entries[i].path, false)"
          @open="(i) => openEntry(entries[i] ?? null)"
          @menu="openMenu"
          @sort="sortBy"
          @collapse="toggleCollapse"
          @expand="toggleExpand"
          @rename="rename"
          @cancel-rename="renaming = null"
        />
      </div>
    </div>

    <TransferPanel :transfers="transfers" @cancel="(id) => explorer.cancelTransfer(id)" @dismiss="dismissTransfer" />

    <footer class="status">
      <span v-if="notice" class="notice" :class="{ error: notice.error }" role="status">{{ notice.text }}</span>
      <span v-else class="parts">
        <span v-for="p in statusParts" :key="p">{{ p }}</span>
      </span>
      <button class="index-state" :data-phase="status?.phase" :title="indexTitle" @click="openSettings()">
        <span v-if="status?.phase === 'indexing' || status?.phase === 'error' || status?.phase === 'readOnly'" class="state-dot" aria-hidden="true"></span>
        {{ indexLine }}
      </button>
      <button
        v-if="!atHome"
        class="toggle"
        :class="{ on: options.showHidden }"
        title="Fichiers cachés (Ctrl+H)"
        aria-label="Fichiers cachés"
        :aria-pressed="options.showHidden"
        @click="toggleHidden"
      >
        <svg viewBox="0 0 20 20" aria-hidden="true">
          <path d="M3 3l14 14M8.2 5.3A7.7 7.7 0 0 1 10 5c4.8 0 7.5 5 7.5 5a12.6 12.6 0 0 1-2.2 2.8M5.4 6.6A12.4 12.4 0 0 0 2.5 10s2.7 5 7.5 5a7.4 7.4 0 0 0 3.2-.7" />
        </svg>
      </button>
    </footer>

    <ul v-if="menu" class="menu" role="menu" :style="{ left: `${menu.x}px`, top: `${menu.y}px` }">
      <template v-if="menu.entry">
        <li><button role="menuitem" @click="menuAction(() => openEntry(current))">Ouvrir <kbd>Entrée</kbd></button></li>
        <li v-if="!menu.entry.dir && previews.full">
          <button role="menuitem" @click="menuAction(() => openViewer())">Aperçu en grand <kbd>Espace</kbd></button>
        </li>
        <li v-if="menuWeb?.norl && menuWeb.opens">
          <button role="menuitem" @click="menuAction((e) => e && web.open({ path: e.path }))">Ouvrir dans Norl</button>
        </li>
        <li v-if="menuOrigin">
          <button role="menuitem" :title="menuOrigin" @click="menuAction(() => menuOrigin && web.open({ url: menuOrigin }))">
            Page d'origine{{ menuWeb?.origin?.host ? ` (${menuWeb.origin.host})` : "" }}{{ menuWeb?.norl ? " dans Norl" : "" }}
          </button>
        </li>
        <li v-if="menu.entry.dir">
          <button role="menuitem" @click="menuAction((e) => e && newTab(e.path))">Ouvrir dans un nouvel onglet</button>
        </li>
        <li v-if="menu.entry.dir">
          <button role="menuitem" @click="menuAction((e) => togglePin(e))">
            {{ pinned(menu.entry.path) ? "Retirer de l'accueil" : "Épingler à l'accueil" }}
          </button>
        </li>
        <li v-if="menu.entry.dir">
          <button role="menuitem" @click="menuAction((e) => e && toggleFavorite(e.path, e.name))">
            {{ fav.has(favPaths, menu.entry.path) ? "Retirer des favoris" : "Ajouter aux favoris" }}
          </button>
        </li>
        <li>
          <button role="menuitem" @click="menuAction(() => openEntry(current, true))">
            Montrer dans l'Explorateur Windows <kbd>Ctrl Entrée</kbd>
          </button>
        </li>
        <li class="sep" role="separator"></li>
        <li><button role="menuitem" @click="menuAction(() => toClip('copy'))">Copier <kbd>Ctrl C</kbd></button></li>
        <li><button role="menuitem" @click="menuAction(() => toClip('move'))">Couper <kbd>Ctrl X</kbd></button></li>
        <li v-if="canPaste && menu.entry.dir">
          <button role="menuitem" @click="menuAction(pasteFromMenu)">Coller dans ce dossier</button>
        </li>
        <li><button role="menuitem" @click="menuAction(() => copyPaths())">Copier le chemin <kbd>Ctrl Maj C</kbd></button></li>
        <li class="sep" role="separator"></li>
        <li><button role="menuitem" @click="menuAction(() => startRename())">Renommer <kbd>F2</kbd></button></li>
        <li class="danger"><button role="menuitem" @click="menuAction(() => askRecycle())">Envoyer à la Corbeille <kbd>Suppr</kbd></button></li>
      </template>
      <template v-else>
        <li>
          <button role="menuitem" :disabled="!canPaste" @click="menuAction(pasteFromMenu)">Coller <kbd>Ctrl V</kbd></button>
        </li>
        <li><button role="menuitem" @click="menuAction(() => newFolder())">Nouveau dossier <kbd>Ctrl Maj N</kbd></button></li>
        <li>
          <button role="menuitem" @click="menuAction(() => toggleHereFavorite())">
            {{ isFavorite ? "Retirer ce dossier des favoris" : "Ajouter ce dossier aux favoris" }}
          </button>
        </li>
        <li><button role="menuitem" @click="menuAction(() => refresh())">Actualiser <kbd>F5</kbd></button></li>
      </template>
    </ul>

    <Viewer
      v-if="viewing && current"
      :entry="current"
      :position="viewerPosition"
      @close="viewing = false"
      @open="onViewerOpen"
      @step="(d) => move(d, false)"
    />

    <div v-if="confirming" class="veil" @mousedown.self="confirming = null">
      <div class="dialog" role="alertdialog" aria-labelledby="confirm-title">
        <h2 id="confirm-title">
          Envoyer {{ confirming.length > 1 ? `ces ${confirming.length} éléments` : "cet élément" }} à la Corbeille ?
        </h2>
        <ul class="doomed">
          <li v-for="e in confirming.slice(0, 6)" :key="e.path">
            {{ e.name }}<span v-if="e.dir" class="doomed-note"> (dossier et son contenu)</span>
          </li>
          <li v-if="confirming.length > 6" class="doomed-note">et {{ confirming.length - 6 }} autre(s)</li>
        </ul>
        <p class="hint">Rien n'est supprimé définitivement : la Corbeille permet de tout restaurer (accueil → Corbeille).</p>
        <div class="buttons">
          <button class="secondary" @click="confirming = null">Annuler</button>
          <button ref="confirmButton" class="primary" @click="recycle">Envoyer à la Corbeille</button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.explorer {
  height: 100%;
  display: flex;
  flex-direction: column;
  position: relative;
  background: var(--rail);
}

/* --- Onglets (seulement s'il y en a plusieurs) */
.tabs {
  display: flex;
  align-items: flex-end;
  gap: 2px;
  padding: 8px 14px 0;
  overflow-x: auto;
  scrollbar-width: none;
}

.tab {
  flex: 0 1 200px;
  min-width: 90px;
  height: 30px;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 0 6px 0 12px;
  border-radius: 9px;
  color: var(--text-2);
  cursor: default;
}

.tab:hover:not(.on) {
  background: var(--hover);
}

.tab.on {
  background: var(--surface);
  color: var(--text);
  font-weight: 600;
  box-shadow: inset 0 0 0 1px var(--rule);
}

.tab-name {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.tab-close,
.tab-new {
  flex: none;
  display: grid;
  place-items: center;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text-2);
  cursor: pointer;
  padding: 0;
}

.tab-close {
  width: 20px;
  height: 20px;
}

.tab-new {
  align-self: center;
  width: 28px;
  height: 26px;
}

.tab-close svg,
.tab-new svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.5;
  stroke-linecap: round;
}

.tab-close:hover,
.tab-new:hover {
  background: var(--hover);
  color: var(--text);
}

/* --- Barre du haut */
.top {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 16px;
  flex-wrap: wrap;
}

.nav,
.actions {
  display: flex;
  align-items: center;
  gap: 4px;
  flex: none;
}

.icon,
.tool,
.toggle {
  height: 34px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 7px;
  border: 1px solid transparent;
  border-radius: var(--r-field);
  background: transparent;
  color: var(--text);
  cursor: pointer;
}

.icon {
  width: 34px;
}

.tool {
  padding: 0 12px 0 10px;
  border-color: var(--rule);
  white-space: nowrap;
}

.icon:hover:not(:disabled),
.tool:hover {
  background: var(--hover);
}

.icon:disabled {
  color: var(--text-2);
  opacity: 0.4;
  cursor: default;
}

.icon svg,
.tool svg,
.toggle svg,
.seg svg {
  width: 17px;
  height: 17px;
  flex: none;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.5;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.title {
  flex: 1 1 200px;
  min-width: 0;
  display: flex;
  align-items: center;
}

.title-button {
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 10px;
  border: 0;
  border-radius: var(--r-field);
  background: transparent;
  padding: 4px 8px;
  cursor: text;
}

.title-button:hover {
  background: var(--hover);
}

/* Jalon 25 : l'étoile des favoris, dorée quand le dossier en est un. */
.fav-star {
  flex: none;
  margin-left: 2px;
  color: var(--text-2);
}

.fav-star.on {
  color: var(--folder);
}

.fav-star.on svg {
  fill: currentColor;
}

.subject-dot {
  width: 12px;
  height: 12px;
  flex: none;
  border-radius: 3px;
  background: var(--subject);
}

h1 {
  margin: 0;
  min-width: 0;
  font: 600 var(--t-title) / 1.2 var(--din);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.address-input {
  flex: 1;
  height: 38px;
  border: 1px solid var(--accent);
  border-radius: var(--r-field);
  padding: 0 12px;
  background: var(--field);
  outline: none;
  user-select: text;
}

.search {
  flex: 0 1 340px;
  min-width: 180px;
  height: 38px;
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 0 8px 0 12px;
  border: 1px solid var(--rule);
  border-radius: var(--r-field);
  background: var(--field);
}

.search:focus-within {
  border-color: var(--accent);
  box-shadow: 0 0 0 1px var(--accent);
}

.search input {
  flex: 1;
  min-width: 0;
  border: 0;
  background: transparent;
  outline: none;
  user-select: text;
}

.search input::placeholder,
.address-input::placeholder {
  color: var(--text-2);
}

.lens {
  width: 16px;
  height: 16px;
  flex: none;
  fill: none;
  stroke: var(--text-2);
  stroke-width: 1.7;
  stroke-linecap: round;
}

.search-key {
  flex: none;
  word-spacing: 2px;
}

.search:focus-within .search-key {
  display: none;
}

.seg {
  display: flex;
  border: 1px solid var(--rule);
  border-radius: var(--r-field);
  overflow: hidden;
}

.seg button {
  width: 34px;
  height: 32px;
  display: grid;
  place-items: center;
  border: 0;
  background: transparent;
  color: var(--text-2);
  cursor: pointer;
}

.seg button:hover {
  color: var(--text);
}

.seg button.on {
  background: var(--hover);
  color: var(--text);
}

.sort select {
  height: 34px;
  border: 1px solid var(--rule);
  border-radius: var(--r-field);
  background: var(--field);
  padding: 0 8px;
  cursor: pointer;
}

.visually-hidden {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}

.pulse {
  flex: none;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--subject);
  animation: breathe 1.2s ease-in-out infinite;
}

@keyframes breathe {
  50% {
    opacity: 0.2;
  }
}

/* --- Corps : le panneau (escalier + grille), ou l'accueil */
.main {
  flex: 1;
  min-height: 0;
  display: flex;
}

.panel {
  flex: 1;
  min-width: 0;
  display: flex;
  margin: 0 16px 10px;
  border-radius: var(--r-panel);
  border: 1px solid var(--rule);
  background: var(--surface);
  overflow: hidden;
}

/* --- Barre d'état */
.status {
  display: flex;
  align-items: center;
  gap: 14px;
  height: 30px;
  padding: 0 12px 4px 18px;
  font: var(--t-small) / 1 var(--din);
  color: var(--text-2);
}

.parts,
.notice {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.parts {
  display: flex;
  gap: 18px;
}

.parts span {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.notice {
  font-family: var(--ui);
  color: var(--text);
}

.notice.error {
  color: var(--danger);
}

.index-state {
  flex: none;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 24px;
  padding: 0 8px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text-2);
  font: inherit;
  cursor: pointer;
}

.index-state:hover {
  background: var(--hover);
  color: var(--text);
}

.index-state[data-phase="noFolder"] {
  color: var(--accent);
}

.index-state[data-phase="error"] {
  color: var(--danger);
}

.state-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
}

.index-state[data-phase="indexing"] .state-dot {
  background: var(--accent);
  animation: breathe 1.4s ease-in-out infinite;
}

.toggle {
  width: 30px;
  height: 24px;
  color: var(--text-2);
}

.toggle svg {
  width: 15px;
  height: 15px;
}

.toggle:hover {
  background: var(--hover);
  color: var(--text);
}

.toggle.on {
  background: var(--sel);
  color: var(--text);
}

/* --- Menu contextuel */
.menu {
  position: fixed;
  z-index: 10;
  min-width: 250px;
  list-style: none;
  margin: 0;
  padding: 5px;
  border: 1px solid var(--rule);
  border-radius: var(--r-float);
  background: var(--raise);
  box-shadow: var(--shadow-menu);
}

.menu button {
  width: 100%;
  height: 30px;
  display: flex;
  align-items: center;
  gap: 16px;
  border: 0;
  border-radius: 7px;
  background: transparent;
  padding: 0 8px 0 10px;
  text-align: left;
  cursor: pointer;
}

.menu button:hover:not(:disabled) {
  background: var(--hover);
}

.menu kbd {
  margin-left: auto;
  border: 0;
  background: transparent;
  padding: 0;
  word-spacing: 3px;
}

.menu .sep {
  height: 1px;
  margin: 4px 8px;
  background: var(--rule);
}

.menu button:disabled {
  opacity: 0.45;
  cursor: default;
}

.menu .danger button {
  color: var(--danger);
}

/* --- Confirmation de la Corbeille */
.veil {
  position: fixed;
  inset: 0;
  z-index: 20;
  display: grid;
  place-items: center;
  background: var(--scrim);
}

.dialog {
  width: min(440px, calc(100% - 32px));
  padding: 20px 22px 18px;
  border-radius: var(--r-dialog);
  background: var(--raise);
  border: 1px solid var(--rule);
  box-shadow: var(--shadow-dialog);
}

.dialog h2 {
  margin: 0 0 12px;
  font: 600 16px / 1.35 var(--din);
}

.doomed {
  margin: 0 0 12px;
  padding: 8px 12px;
  list-style: none;
  border-radius: 8px;
  background: var(--field);
  border: 1px solid var(--rule);
  max-height: 160px;
  overflow: auto;
  word-break: break-word;
}

.doomed li + li {
  margin-top: 2px;
}

.doomed-note {
  color: var(--text-2);
}

.hint {
  margin: 0 0 18px;
  font-size: var(--t-small);
  color: var(--text-2);
}

.buttons {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

@media (max-width: 1240px) {
  .tool span {
    display: none;
  }

  .tool {
    width: 34px;
    padding: 0;
  }
}

@media (max-width: 1120px) {
  .sort {
    display: none;
  }

  .search {
    flex-basis: 260px;
  }
}

@media (max-width: 760px) {
  .search-key {
    display: none;
  }
}
</style>
