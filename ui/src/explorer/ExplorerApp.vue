<script setup lang="ts">
// L'explorateur de fichiers (jalon 10) : une fenêtre ordinaire, qui parcourt
// tous les lecteurs et cherche dans le dossier affiché quand il est indexé.
// Jalon 11 : onglets, arbre, copier/couper/coller, glisser-déposer, transferts,
// ouverture à la bonne page.
import { computed, nextTick, onMounted, onUnmounted, reactive, ref, watch } from "vue";
import {
  api,
  atOf,
  explorer,
  onDirChanged,
  onExplore,
  onStatus,
  onTransfer,
  openSettings,
  type EntryView,
  type ExplorerSearch,
  type Hit,
  type Listing,
  type ListOptions,
  type Places,
  type Preview,
  type Snippet,
  type SortBy,
  type Status,
  type TransferMode,
  type TransferView,
} from "../api";
import FileList from "./FileList.vue";
import PreviewPane from "./PreviewPane.vue";
import SearchResults from "./SearchResults.vue";
import Sidebar from "./Sidebar.vue";
import TransferPanel from "./TransferPanel.vue";
import * as dnd from "./dnd";
import * as tree from "./tree";
import { size } from "./format";

// --- Réglages de la vue, gardés d'une ouverture à l'autre (confort seulement :
// sans stockage, on repart des valeurs par défaut).
const STORE = "indexfiles.explorer";
function loadPrefs(): { options: ListOptions; preview: boolean } {
  const fallback = { options: { showHidden: false, sort: "name" as SortBy, descending: false }, preview: true };
  try {
    const raw = localStorage.getItem(STORE);
    return raw ? { ...fallback, ...JSON.parse(raw) } : fallback;
  } catch {
    return fallback;
  }
}
const prefs = loadPrefs();
const options = reactive<ListOptions>({ ...prefs.options });
const showPreview = ref(prefs.preview);
watch([options, showPreview], () => {
  try {
    localStorage.setItem(STORE, JSON.stringify({ options, preview: showPreview.value }));
  } catch {
    // Stockage indisponible : tant pis.
  }
});

// --- État
const listing = ref<Listing | null>(null);
const places = ref<Places | null>(null);
const status = ref<Status | null>(null);
const selected = ref(new Set<string>());
const cursor = ref(-1);
let anchor = -1;
const renaming = ref<string | null>(null);
// Les onglets (jalon 11) : chacun garde son dossier et son historique ; la
// liste affichée est celle de l'onglet actif, relue en changeant d'onglet.
interface Tab {
  id: number;
  dir: string;
  back: string[];
  forward: string[];
  /** L'élément sous le curseur quand on a quitté l'onglet. */
  cursorPath: string | null;
}
let tabSeq = 0;
const tabs = ref<Tab[]>([]);
const active = ref(0);
const tab = computed<Tab | undefined>(() => tabs.value[active.value]);
const back = computed(() => tab.value?.back ?? []);
const forward = computed(() => tab.value?.forward ?? []);
const notice = ref<{ text: string; error: boolean } | null>(null);
const loading = ref(false);
const list = ref<InstanceType<typeof FileList> | null>(null);
const searchInput = ref<HTMLInputElement | null>(null);
const addressInput = ref<HTMLInputElement | null>(null);
const editingAddress = ref(false);
const address = ref("");

const entries = computed(() => listing.value?.entries ?? []);
const current = computed<EntryView | null>(() => entries.value[cursor.value] ?? null);

function say(text: string, error = false) {
  notice.value = { text, error };
}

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
  try {
    const next = await explorer.list(path, { ...options });
    if (mine !== listSeq) return;
    const previous = listing.value;
    const same = previous?.dir === next.dir;
    if (how.push !== false && previous && !same && tab.value) {
      tab.value.back.push(previous.dir);
      tab.value.forward = [];
    }
    if (tab.value) tab.value.dir = next.dir;
    const keep = same ? [...selected.value] : [];
    const cursorPath = same ? current.value?.path : undefined;
    listing.value = next;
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
      const alive = new Set(next.entries.map((e) => e.path));
      selected.value = new Set(keep.filter((p) => alive.has(p)));
      const i = cursorPath ? next.entries.findIndex((e) => e.path === cursorPath) : -1;
      cursor.value = i >= 0 ? i : Math.min(cursor.value, next.entries.length - 1);
    } else {
      cursor.value = next.entries.length > 0 ? 0 : -1;
      selected.value = new Set(cursor.value === 0 ? [next.entries[0].path] : []);
      void nextTick(() => list.value?.toTop());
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

function selectOnly(path: string) {
  const i = entries.value.findIndex((e) => e.path.toLowerCase() === path.toLowerCase());
  cursor.value = i;
  anchor = i;
  selected.value = new Set(i >= 0 ? [entries.value[i].path] : []);
  void nextTick(() => list.value?.reveal(i));
}

function refresh() {
  if (listing.value) void load(listing.value.dir, { push: false });
}

function goBack() {
  const dir = tab.value?.back.pop();
  if (!dir || !listing.value) return;
  tab.value?.forward.push(listing.value.dir);
  void load(dir, { push: false, select: listing.value.dir });
}

function goForward() {
  const dir = tab.value?.forward.pop();
  if (!dir || !listing.value) return;
  tab.value?.back.push(listing.value.dir);
  void load(dir, { push: false });
}

function goUp() {
  const l = listing.value;
  if (l?.parent) void load(l.parent, { select: l.dir });
}

function go(path: string) {
  void load(path);
}

// --- Onglets (jalon 11)
function makeTab(dir: string): Tab {
  return { id: ++tabSeq, dir, back: [], forward: [], cursorPath: null };
}

/** Ouvre `dir` dans un nouvel onglet ; en arrière-plan si `activate` est faux
 * (clic du milieu, comme un navigateur). */
function newTab(dir: string, activate = true) {
  tabs.value.splice(active.value + 1, 0, makeTab(dir));
  if (activate) void switchTab(active.value + 1);
}

async function switchTab(index: number) {
  if (index < 0 || index >= tabs.value.length) return;
  if (tab.value && index !== active.value) tab.value.cursorPath = current.value?.path ?? null;
  active.value = index;
  query.value = "";
  const t = tabs.value[index];
  await load(t.dir, { push: false, select: t.cursorPath });
}

/** Va à l'onglet déjà ouvert sur `dir`, sinon en ouvre un. */
function focusTab(dir: string) {
  const i = tabs.value.findIndex((t) => t.dir.toLowerCase() === dir.toLowerCase());
  if (i >= 0) void switchTab(i);
  else newTab(dir);
}

function closeTab(index: number) {
  if (tabs.value.length <= 1) return;
  tabs.value.splice(index, 1);
  if (index < active.value || active.value >= tabs.value.length) active.value = Math.max(0, active.value - 1);
  if (index <= active.value || index === tabs.value.length) void switchTab(active.value);
}

function tabName(t: Tab): string {
  const parts = t.dir.split(/[\\/]/).filter(Boolean);
  return parts.at(-1) ?? t.dir;
}

// Les onglets ouverts sont gardés d'une ouverture à l'autre (confort seulement).
const TABS = "indexfiles.explorer.tabs";
watch(
  () => [tabs.value.map((t) => t.dir), active.value] as const,
  ([dirs, index]) => {
    try {
      localStorage.setItem(TABS, JSON.stringify({ dirs, active: index }));
    } catch {
      // Stockage indisponible.
    }
  },
  { deep: true },
);

function savedTabs(): { dirs: string[]; active: number } | null {
  try {
    const saved = JSON.parse(localStorage.getItem(TABS) ?? "null");
    if (saved && Array.isArray(saved.dirs) && saved.dirs.every((d: unknown) => typeof d === "string")) return saved;
  } catch {
    // Rien de lisible : un seul onglet.
  }
  return null;
}

// --- Presse-papiers de l'explorateur (jalon 11) : copier/couper puis coller.
// Interne à IndexFiles : le presse-papiers de Windows (CF_HDROP) n'est pas
// branché, voir docs/jalon11.md.
const clip = ref<{ paths: string[]; mode: TransferMode } | null>(null);
const cutSet = computed(() => new Set(clip.value?.mode === "move" ? clip.value.paths : []));

function toClip(mode: TransferMode) {
  const paths = targets().map((e) => e.path);
  if (!paths.length) return;
  clip.value = { paths, mode };
  const n = paths.length;
  say(`${n} élément${n > 1 ? "s" : ""} ${mode === "copy" ? "copié" : "coupé"}${n > 1 ? "s" : ""} : Ctrl+V pour coller.`);
}

function paste(dest = listing.value?.dir) {
  if (!clip.value || !dest) return;
  void startTransfer(clip.value.paths, dest, clip.value.mode);
  // Couper puis coller : une seule fois (les fichiers ont changé de place).
  if (clip.value.mode === "move") clip.value = null;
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
  if (shown && t.dest.toLowerCase() === shown && t.targets.length) {
    void load(listing.value!.dir, { push: false, select: t.targets[0] });
  }
  void tree.refresh(t.dest);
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
  if (!sources.length) return;
  void startTransfer(sources, dest, dnd.mode(e, sources, dest));
}

function onCrumbOver(e: DragEvent, path: string) {
  dnd.over(e, path);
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

/** Les chemins visés par une action : la sélection, sinon le curseur. */
function targets(): EntryView[] {
  const chosen = entries.value.filter((e) => selected.value.has(e.path));
  if (chosen.length) return chosen;
  return current.value ? [current.value] : [];
}

// --- Actions
async function openEntry(entry: EntryView | null, reveal = false) {
  if (!entry) return;
  if (!entry.valid) return say("ce nom n'est pas de l'Unicode valide : impossible de l'ouvrir d'ici", true);
  if (entry.dir && !reveal) return void load(entry.path);
  try {
    await explorer.open(entry.path, reveal);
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
  if (!listing.value) return;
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
  try {
    await explorer.recycle(chosen.map((e) => e.path));
    const index = cursor.value;
    await load(listing.value!.dir, { push: false });
    selected.value = new Set();
    cursor.value = Math.min(index, entries.value.length - 1);
    if (cursor.value >= 0) selected.value = new Set([entries.value[cursor.value].path]);
    say(`${chosen.length} élément${chosen.length > 1 ? "s" : ""} envoyé${chosen.length > 1 ? "s" : ""} à la Corbeille.`);
  } catch (e) {
    say(String(e), true);
  }
}

async function copyPaths() {
  const paths = targets().map((e) => e.path);
  if (!paths.length && listing.value) paths.push(listing.value.dir);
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

function toggleHidden() {
  options.showHidden = !options.showHidden;
  refresh();
  void tree.reload(options.showHidden);
}

// L'arbre suit le dossier affiché.
watch(
  () => listing.value?.dir,
  (dir) => dir && void tree.reveal(dir),
);

// --- Menu contextuel (le menu de WebView2 n'a rien d'utile ici)
/** `entry` : l'élément visé ; `null` : le fond de la liste (le dossier affiché). */
const menu = ref<{ x: number; y: number; entry: EntryView | null } | null>(null);

function openMenu(index: number, x: number, y: number) {
  const entry = entries.value[index] ?? null;
  if (entry && !selected.value.has(entry.path)) pick(index, "single");
  else if (entry) cursor.value = index;
  const height = entry ? 340 : 150;
  menu.value = { x: Math.min(x, window.innerWidth - 250), y: Math.min(y, window.innerHeight - height), entry };
}

/** Coller depuis le menu : dans le dossier visé, sinon dans le dossier affiché. */
function pasteFromMenu(entry: EntryView | null) {
  paste(entry?.dir ? entry.path : listing.value?.dir);
}

/** L'élément visé est lu **avant** de fermer le menu : l'action le reçoit. */
function menuAction(action: (entry: EntryView | null) => void) {
  const entry = menu.value?.entry ?? null;
  menu.value = null;
  action(entry);
}

// --- Barre d'adresse
function editAddress() {
  if (!listing.value) return;
  address.value = listing.value.dir;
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
    void load(address.value);
  } else if (e.key === "Escape") {
    e.preventDefault();
    editingAddress.value = false;
  }
}

// --- Recherche dans le dossier affiché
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
  if (!listing.value) return;
  const mine = ++searchSeq;
  const r = await explorer.search(mine, text, listing.value.dir);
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
    return void load(hit.path);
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

// --- Aperçu
const preview = ref<Preview | null>(null);
let previewSeq = 0;
let previewTimer: number | undefined;

watch(
  [() => current.value?.path, showPreview],
  () => {
    window.clearTimeout(previewTimer);
    const entry = current.value;
    if (!entry || !showPreview.value || !entry.valid) return;
    const mine = ++previewSeq;
    // Défilement rapide au clavier : on n'extrait que là où l'on s'arrête.
    previewTimer = window.setTimeout(async () => {
      const p = await explorer.preview(mine, entry.path);
      if (mine === previewSeq) preview.value = p;
    }, 120);
  },
);

// --- Clavier
let typed = "";
let typedAt = 0;

function onKey(e: KeyboardEvent) {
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
  const target = e.target as HTMLElement | null;
  if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) return;
  const ctrl = e.ctrlKey;
  const k = e.key;
  // Pendant une recherche, la liste du dossier est cachée : le clavier agit
  // sur les résultats (après un clic sur l'un d'eux, le champ n'a plus le
  // focus), jamais sur des fichiers qu'on ne voit pas.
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
    if (e.altKey && (k === "d" || k === "D")) return editAddress(), true;
    if (e.altKey && (k === "p" || k === "P")) return (showPreview.value = !showPreview.value), true;
    if (e.altKey) return false;
    if (ctrl && e.shiftKey && (k === "N" || k === "n")) return void newFolder(), true;
    if (ctrl && e.shiftKey && (k === "C" || k === "c")) return void copyPaths(), true;
    // Du texte est sélectionné (l'aperçu) : Ctrl+C le copie, comme partout.
    if (ctrl && (k === "c" || k === "C") && window.getSelection()?.toString()) return false;
    if (ctrl && (k === "c" || k === "C")) return toClip("copy"), true;
    if (ctrl && (k === "x" || k === "X")) return toClip("move"), true;
    if (ctrl && (k === "v" || k === "V")) return paste(), true;
    if (ctrl && (k === "t" || k === "T")) return listing.value && newTab(listing.value.dir), true;
    if (ctrl && (k === "w" || k === "W")) return closeTab(active.value), true;
    if (ctrl && k === "Tab") {
      const n = tabs.value.length;
      return void switchTab((active.value + (e.shiftKey ? n - 1 : 1)) % n), true;
    }
    if (ctrl && (k === "l" || k === "L")) return editAddress(), true;
    if ((ctrl && (k === "f" || k === "F")) || k === "F3") return searchInput.value?.focus(), true;
    if (ctrl && (k === "h" || k === "H")) return toggleHidden(), true;
    if (ctrl && (k === "a" || k === "A")) {
      selected.value = new Set(entries.value.map((x) => x.path));
      return true;
    }
    switch (k) {
      case "ArrowDown":
        return move(1, e.shiftKey), true;
      case "ArrowUp":
        return move(-1, e.shiftKey), true;
      case "PageDown":
        return move(15, e.shiftKey), true;
      case "PageUp":
        return move(-15, e.shiftKey), true;
      case "Home":
        return move(-entries.value.length, e.shiftKey), true;
      case "End":
        return move(entries.value.length, e.shiftKey), true;
      case "Enter":
        return void openEntry(current.value, ctrl), true;
      case "Backspace":
        return goBack(), true;
      case "F2":
        return startRename(), true;
      case "F5":
        return refresh(), true;
      case "Delete":
        return askRecycle(), true;
      case "Escape":
        selected.value = new Set();
        return true;
    }
    // Saisie au vol : taper « td » va au premier nom qui commence par « td ».
    if (!ctrl && k.length === 1 && k !== " ") {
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
let changeTimer: number | undefined;

onMounted(async () => {
  window.addEventListener("keydown", onKey);
  window.addEventListener("mousedown", onDocMouseDown);
  window.addEventListener("contextmenu", (e) => e.preventDefault());
  unlisten.push(await onStatus((s) => (status.value = s)));
  // Déjà ouvert, et appelé depuis la fenêtre de recherche (Ctrl+E) : un
  // nouvel onglet, pour ne pas perdre le dossier en cours.
  unlisten.push(await onExplore((path) => focusTab(path)));
  unlisten.push(await onTransfer(onTransferEvent));
  unlisten.push(
    await onDirChanged((dir) => {
      void tree.refresh(dir);
      if (dir !== listing.value?.dir || renaming.value) return;
      window.clearTimeout(changeTimer);
      changeTimer = window.setTimeout(refresh, 50);
    }),
  );
  const [target, s, p] = await Promise.all([explorer.target(), api.status(), explorer.places()]);
  status.value = s;
  places.value = p;
  tree.setRoots(p.drives);
  if (options.showHidden) void tree.reload(true);
  const home = p.places.find((x) => x.kind === "home")?.path;
  const start = s.root ?? home ?? p.drives[0]?.path;
  // Les onglets de la dernière fois, plus celui demandé (Ctrl+E, --explorer).
  const saved = savedTabs();
  tabs.value = (saved?.dirs.length ? saved.dirs : start ? [start] : []).map(makeTab);
  active.value = Math.min(saved?.active ?? 0, Math.max(0, tabs.value.length - 1));
  if (target) {
    // Un onglet déjà sur ce dossier sert ; sinon, un de plus. (Un fichier
    // demandé ouvre un onglet de plus, sur son dossier, fichier sélectionné.)
    const i = tabs.value.findIndex((t) => t.dir.toLowerCase() === target.toLowerCase());
    if (i >= 0) active.value = i;
    else {
      tabs.value.push(makeTab(target));
      active.value = tabs.value.length - 1;
    }
  }
  if (tab.value) await load(tab.value.dir, { push: false });
  // Un dossier de la dernière fois a disparu : l'onglet repart du départ.
  if (!listing.value && start && tab.value) {
    tab.value.dir = start;
    await load(start, { push: false });
  }
});

onUnmounted(() => {
  unlisten.forEach((f) => f());
  window.removeEventListener("keydown", onKey);
  window.removeEventListener("mousedown", onDocMouseDown);
});

// --- Barre d'état
const statusLine = computed(() => {
  const l = listing.value;
  if (!l) return "";
  const parts = [`${l.entries.length.toLocaleString("fr-FR")} élément${l.entries.length > 1 ? "s" : ""}`];
  const chosen = entries.value.filter((e) => selected.value.has(e.path));
  if (chosen.length > 1) {
    const bytes = chosen.reduce((sum, e) => sum + (e.dir ? 0 : e.size), 0);
    parts.push(`${chosen.length} sélectionnés (${size(bytes)})`);
  }
  if (l.hidden) parts.push(`${l.hidden} caché${l.hidden > 1 ? "s" : ""} (Ctrl+H)`);
  if (l.unreadable) parts.push(`${l.unreadable} illisible${l.unreadable > 1 ? "s" : ""}`);
  if (l.truncated) parts.push(`${l.truncated.toLocaleString("fr-FR")} non affichés`);
  return parts.join(" · ");
});

const indexLine = computed(() => {
  const s = status.value;
  if (!s) return "";
  const n = `${s.docs.toLocaleString("fr-FR")} documents indexés`;
  switch (s.phase) {
    case "noFolder":
      return "aucun dossier indexé";
    case "indexing":
      return `indexation en cours, ${n}`;
    case "watching":
      return n;
    case "readOnly":
      return `${n}, lecture seule`;
    case "error":
      return s.message ?? "erreur d'indexation";
  }
  return "";
});

const searchPlaceholder = computed(() =>
  listing.value?.searchable ? `Rechercher dans ${listing.value.crumbs.at(-1)?.name ?? "ce dossier"}` : "Rechercher dans l'index",
);
</script>

<template>
  <div class="explorer">
    <nav class="tabs" role="tablist" aria-label="Onglets">
      <div
        v-for="(t, i) in tabs"
        :key="t.id"
        class="tab"
        role="tab"
        :class="{ on: i === active }"
        :aria-selected="i === active"
        :title="t.dir"
        @mousedown.left="switchTab(i)"
        @auxclick.prevent="$event.button === 1 && closeTab(i)"
        @mousedown.middle.prevent
        @dragover="dnd.over($event, t.dir)"
        @drop.prevent="onDrop(t.dir, $event)"
      >
        <span class="tab-name">{{ tabName(t) }}</span>
        <button
          v-if="tabs.length > 1"
          class="tab-close"
          title="Fermer l'onglet (Ctrl+W)"
          aria-label="Fermer l'onglet"
          @mousedown.stop
          @click="closeTab(i)"
        >
          ×
        </button>
      </div>
      <button
        class="tab-new"
        title="Nouvel onglet (Ctrl+T)"
        aria-label="Nouvel onglet"
        @click="listing && newTab(listing.dir)"
      >
        +
      </button>
    </nav>
    <header class="toolbar">
      <div class="nav">
        <button class="icon" title="Précédent (Alt+←)" aria-label="Précédent" :disabled="!back.length" @click="goBack">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M12.5 4.5 7 10l5.5 5.5" /></svg>
        </button>
        <button class="icon" title="Suivant (Alt+→)" aria-label="Suivant" :disabled="!forward.length" @click="goForward">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M7.5 4.5 13 10l-5.5 5.5" /></svg>
        </button>
        <button class="icon" title="Dossier parent (Alt+↑)" aria-label="Dossier parent" :disabled="!listing?.parent" @click="goUp">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M10 15.5V5M5 9.5 10 4.5l5 5" /></svg>
        </button>
        <button class="icon" title="Actualiser (F5)" aria-label="Actualiser" @click="refresh">
          <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M15.5 10a5.5 5.5 0 1 1-1.6-3.9M15.5 4v3.5H12" /></svg>
        </button>
      </div>

      <div class="address" :class="{ editing: editingAddress }" @click.self="editAddress">
        <input
          v-if="editingAddress"
          ref="addressInput"
          v-model="address"
          class="address-input"
          spellcheck="false"
          aria-label="Adresse"
          @keydown="onAddressKey"
          @blur="editingAddress = false"
        />
        <template v-else-if="listing">
          <template v-for="(c, i) in listing.crumbs" :key="c.path">
            <span v-if="i > 0" class="sep" aria-hidden="true">›</span>
            <button
              class="crumb"
              :title="c.path"
              @click="go(c.path)"
              @dragover="onCrumbOver($event, c.path)"
              @drop.prevent="onDrop(c.path, $event)"
            >
              {{ c.name }}
            </button>
          </template>
          <span class="grow" @click="editAddress"></span>
        </template>
        <span v-if="loading" class="pulse" aria-hidden="true"></span>
      </div>

      <label class="search" :class="{ off: !listing?.searchable }">
        <svg class="lens" viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="10.5" cy="10.5" r="6.5" />
          <line x1="15.5" y1="15.5" x2="20.5" y2="20.5" />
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
      </label>

      <div class="actions">
        <button class="icon" title="Réglages" aria-label="Réglages" @click="openSettings()">
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <circle cx="12" cy="12" r="3.2" />
            <path
              d="M12 2.8v2.6M12 18.6v2.6M21.2 12h-2.6M5.4 12H2.8M18.5 5.5l-1.8 1.8M7.3 16.7l-1.8 1.8M18.5 18.5l-1.8-1.8M7.3 7.3 5.5 5.5"
            />
          </svg>
        </button>
        <button class="icon" title="Nouveau dossier (Ctrl+Maj+N)" aria-label="Nouveau dossier" @click="newFolder">
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M2.5 5.5A1.5 1.5 0 0 1 4 4h3.6l1.6 1.8H16a1.5 1.5 0 0 1 1.5 1.5v7.2A1.5 1.5 0 0 1 16 16H4a1.5 1.5 0 0 1-1.5-1.5zM10 8.5v5M7.5 11h5" />
          </svg>
        </button>
        <button
          class="icon"
          :class="{ on: options.showHidden }"
          title="Fichiers cachés (Ctrl+H)"
          aria-label="Fichiers cachés"
          :aria-pressed="options.showHidden"
          @click="toggleHidden"
        >
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M2.5 10s2.7-5 7.5-5 7.5 5 7.5 5-2.7 5-7.5 5-7.5-5-7.5-5z" />
            <circle cx="10" cy="10" r="2.2" />
          </svg>
        </button>
        <button
          class="icon"
          :class="{ on: showPreview }"
          title="Volet d'aperçu (Alt+P)"
          aria-label="Volet d'aperçu"
          :aria-pressed="showPreview"
          @click="showPreview = !showPreview"
        >
          <svg viewBox="0 0 20 20" aria-hidden="true"><rect x="3" y="4" width="14" height="12" rx="1.5" /><path d="M12 4v12" /></svg>
        </button>
      </div>
    </header>

    <p v-if="status?.phase === 'noFolder'" class="banner">
      Aucun dossier n'est indexé : l'explorateur parcourt tes lecteurs, mais la recherche dans le
      contenu est vide.
      <button class="primary" @click="openSettings()">Choisir un dossier à indexer</button>
    </p>

    <div class="main">
      <Sidebar
        :places="places"
        :current="listing?.dir ?? ''"
        @go="go"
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
      <FileList
        v-else
        ref="list"
        :entries="entries"
        :selected="selected"
        :cursor="cursor"
        :renaming="renaming"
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
        @rename="rename"
        @cancel-rename="renaming = null"
      />
      <p v-if="!searching && listing && entries.length === 0" class="empty">Ce dossier est vide.</p>

      <PreviewPane v-if="showPreview && !searching" :entry="current" :preview="preview" :count="entries.length" />
    </div>

    <TransferPanel :transfers="transfers" @cancel="(id) => explorer.cancelTransfer(id)" @dismiss="dismissTransfer" />

    <footer class="status">
      <span v-if="notice" class="notice" :class="{ error: notice.error }" role="status">{{ notice.text }}</span>
      <span v-else class="line">{{ statusLine }}</span>
      <span class="index" :data-phase="status?.phase">{{ indexLine }}</span>
    </footer>

    <ul v-if="menu" class="menu" role="menu" :style="{ left: `${menu.x}px`, top: `${menu.y}px` }">
      <template v-if="menu.entry">
        <li><button role="menuitem" @click="menuAction(() => openEntry(current))">Ouvrir <kbd>Entrée</kbd></button></li>
        <li v-if="menu.entry.dir">
          <button role="menuitem" @click="menuAction((e) => e && newTab(e.path))">
            Ouvrir dans un nouvel onglet
          </button>
        </li>
        <li>
          <button role="menuitem" @click="menuAction(() => openEntry(current, true))">
            Montrer dans l'Explorateur Windows <kbd>Ctrl</kbd><kbd>Entrée</kbd>
          </button>
        </li>
        <li class="sep" role="separator"></li>
        <li><button role="menuitem" @click="menuAction(() => toClip('copy'))">Copier <kbd>Ctrl</kbd><kbd>C</kbd></button></li>
        <li><button role="menuitem" @click="menuAction(() => toClip('move'))">Couper <kbd>Ctrl</kbd><kbd>X</kbd></button></li>
        <li v-if="clip && menu.entry.dir">
          <button role="menuitem" @click="menuAction(pasteFromMenu)">Coller dans ce dossier</button>
        </li>
        <li><button role="menuitem" @click="menuAction(() => copyPaths())">Copier le chemin <kbd>Ctrl</kbd><kbd>Maj</kbd><kbd>C</kbd></button></li>
        <li class="sep" role="separator"></li>
        <li><button role="menuitem" @click="menuAction(() => startRename())">Renommer <kbd>F2</kbd></button></li>
        <li class="danger"><button role="menuitem" @click="menuAction(() => askRecycle())">Envoyer à la Corbeille <kbd>Suppr</kbd></button></li>
      </template>
      <template v-else>
        <li>
          <button role="menuitem" :disabled="!clip" @click="menuAction(pasteFromMenu)">Coller <kbd>Ctrl</kbd><kbd>V</kbd></button>
        </li>
        <li><button role="menuitem" @click="menuAction(() => newFolder())">Nouveau dossier <kbd>Ctrl</kbd><kbd>Maj</kbd><kbd>N</kbd></button></li>
        <li><button role="menuitem" @click="menuAction(() => refresh())">Actualiser <kbd>F5</kbd></button></li>
      </template>
    </ul>

    <div v-if="confirming" class="veil" @mousedown.self="confirming = null">
      <div class="dialog" role="alertdialog" aria-labelledby="confirm-title">
        <h2 id="confirm-title">
          Envoyer {{ confirming.length > 1 ? `ces ${confirming.length} éléments` : "cet élément" }} à la Corbeille ?
        </h2>
        <ul class="doomed">
          <li v-for="e in confirming.slice(0, 6)" :key="e.path">{{ e.name }}{{ e.dir ? " (dossier et son contenu)" : "" }}</li>
          <li v-if="confirming.length > 6">et {{ confirming.length - 6 }} autre(s)</li>
        </ul>
        <p class="hint">Rien n'est supprimé définitivement : la Corbeille permet de tout restaurer.</p>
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
}

.tabs {
  display: flex;
  align-items: flex-end;
  gap: 2px;
  padding: 6px 8px 0;
  background: var(--paper);
  border-bottom: 1px solid var(--line);
  overflow-x: auto;
}

.tab {
  display: flex;
  align-items: center;
  gap: 6px;
  max-width: 200px;
  padding: 5px 8px 5px 12px;
  border: 1px solid transparent;
  border-bottom: 0;
  border-radius: 7px 7px 0 0;
  font-size: var(--t-small);
  color: var(--muted);
  cursor: default;
}

.tab:hover {
  color: var(--graphite);
}

.tab.on {
  background: var(--panel);
  border-color: var(--line);
  color: var(--graphite);
  font-weight: 600;
  margin-bottom: -1px;
  padding-bottom: 6px;
}

.tab-name {
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.tab-close,
.tab-new {
  border: 0;
  border-radius: 4px;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
  line-height: 1;
}

.tab-close {
  width: 18px;
  height: 18px;
  padding: 0;
}

.tab-new {
  align-self: center;
  width: 26px;
  height: 24px;
  font-size: 16px;
}

.tab-close:hover,
.tab-new:hover {
  background: var(--row-active);
  color: var(--graphite);
}

.toolbar {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 10px;
  border-bottom: 1px solid var(--line);
}

.nav,
.actions {
  display: flex;
  gap: 2px;
  flex: none;
}

.icon {
  width: 32px;
  height: 32px;
  display: grid;
  place-items: center;
  border: 0;
  border-radius: 7px;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
}

.icon:hover:not(:disabled),
.icon.on {
  background: var(--row-active);
  color: var(--graphite);
}

.icon:disabled {
  opacity: 0.35;
  cursor: default;
}

.icon svg {
  width: 18px;
  height: 18px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.address {
  flex: 1;
  min-width: 0;
  height: 32px;
  display: flex;
  align-items: center;
  gap: 2px;
  padding: 0 6px;
  border: 1px solid var(--line);
  border-radius: 7px;
  background: var(--paper);
  overflow: hidden;
  cursor: text;
}

.address.editing {
  border-color: var(--focus);
}

.address-input {
  flex: 1;
  border: 0;
  background: transparent;
  outline: none;
  user-select: text;
}

.crumb {
  flex: none;
  max-width: 220px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  padding: 3px 6px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  cursor: pointer;
}

.crumb:hover {
  background: var(--row-active);
}

.crumb:last-of-type {
  font-weight: 600;
}

.sep {
  color: var(--muted);
}

.grow {
  flex: 1;
  align-self: stretch;
}

.search {
  width: 280px;
  flex: none;
  height: 32px;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 10px;
  border: 1px solid var(--line);
  border-radius: 7px;
  background: var(--paper);
}

.search:focus-within {
  border-color: var(--focus);
}

.search input {
  flex: 1;
  min-width: 0;
  border: 0;
  background: transparent;
  outline: none;
  user-select: text;
}

.lens {
  width: 16px;
  height: 16px;
  flex: none;
  fill: none;
  stroke: var(--amber);
  stroke-width: 2.4;
  stroke-linecap: round;
}

.search.off .lens {
  stroke: var(--muted);
}

.banner {
  display: flex;
  align-items: center;
  gap: 14px;
  margin: 0;
  padding: 8px 14px;
  border-bottom: 1px solid var(--line);
  background: var(--paper);
  font-size: var(--t-small);
}

.banner .primary {
  margin-left: auto;
  flex: none;
  padding: 5px 12px;
}

.main {
  flex: 1;
  min-height: 0;
  display: flex;
  position: relative;
}

.empty {
  position: absolute;
  left: 230px;
  top: 50px;
  color: var(--muted);
  font-style: italic;
}

.status {
  display: flex;
  gap: 16px;
  padding: 6px 14px;
  border-top: 1px solid var(--line);
  background: var(--paper);
  font-size: var(--t-small);
  color: var(--muted);
}

.line,
.notice {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.notice {
  color: var(--graphite);
}

.notice.error,
.index[data-phase="error"] {
  color: var(--danger);
}

.index {
  flex: none;
}

.pulse {
  flex: none;
  width: 7px;
  height: 7px;
  margin-left: 6px;
  border-radius: 50%;
  background: var(--amber);
  animation: breathe 1.2s ease-in-out infinite;
}

@keyframes breathe {
  50% {
    opacity: 0.25;
  }
}

.menu {
  position: fixed;
  z-index: 10;
  min-width: 220px;
  list-style: none;
  margin: 0;
  padding: 5px;
  border: 1px solid var(--line);
  border-radius: 8px;
  background: var(--panel);
  box-shadow: 0 8px 24px rgb(0 0 0 / 0.18);
}

.menu button {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 4px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  padding: 6px 10px;
  text-align: left;
  cursor: pointer;
}

.menu button:hover {
  background: var(--row-active);
}

.menu kbd {
  margin-left: auto;
}

.menu kbd + kbd {
  margin-left: 2px;
}

.menu .sep {
  height: 1px;
  margin: 4px 6px;
  background: var(--line);
}

.menu button:disabled {
  opacity: 0.45;
  cursor: default;
}

.menu .danger button {
  color: var(--danger);
}

.veil {
  position: fixed;
  inset: 0;
  z-index: 20;
  display: grid;
  place-items: center;
  background: rgb(0 0 0 / 0.25);
}

.dialog {
  width: min(440px, calc(100% - 32px));
  padding: 18px 20px;
  border-radius: 10px;
  background: var(--panel);
  border: 1px solid var(--line);
  box-shadow: 0 16px 40px rgb(0 0 0 / 0.25);
}

.dialog h2 {
  margin: 0 0 10px;
  font: 600 16px / 1.35 var(--ui-display);
}

.doomed {
  margin: 0 0 10px;
  padding-left: 18px;
  font-size: var(--t-body);
  word-break: break-word;
}

.hint {
  margin: 0 0 16px;
  font-size: var(--t-small);
  color: var(--muted);
}

.buttons {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

.primary,
.secondary {
  border-radius: 8px;
  padding: 7px 14px;
  font-weight: 600;
  cursor: pointer;
}

.primary {
  border: 0;
  background: var(--ink);
  color: #fff;
}

.secondary {
  border: 1px solid var(--line);
  background: transparent;
}

@media (prefers-color-scheme: dark) {
  .primary {
    background: var(--amber);
    color: var(--ink);
  }
}

@media (max-width: 900px) {
  .search {
    width: 200px;
  }
}
</style>
