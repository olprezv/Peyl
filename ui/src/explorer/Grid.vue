<script setup lang="ts">
// La grille de vignettes (jalon 14) : la vue principale de l'explorateur.
// Même données et mêmes événements que la liste (FileList) : l'explorateur
// garde la sélection, le curseur et le clavier ; la grille dit seulement
// combien de colonnes elle a (flèches haut et bas). Virtuelle : seules les
// rangées visibles (plus une marge) existent dans la page.
//
// Jalon 23 : groupée par période (`layout`, la mise en page de la vue « Par
// date ») : les en-têtes des groupes et le trait « dernière visite » sur
// toute la largeur, chaque groupe sur des rangées à lui. La grille dit alors
// elle-même quelle tuile est au-dessus ou au-dessous (`vertical`).
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { family, type EntryView } from "../api";
import * as dnd from "./dnd";
import { date, indexLabel, size as fmtSize } from "./format";
import { firstBelow, planGrid, vertical as verticalIn, type EntryRow } from "./gridPlan";
import { arrivalLabel, dateOf, progressLabel, progressRatio, type DateBasis, type Layout } from "./groups";
import { icons, want as wantIcons } from "./icons";
import { failed as thumbFailed, requestSize, thumbOf, want as wantThumbs } from "./thumbs";

const props = defineProps<{
  entries: EntryView[];
  selected: Set<string>;
  cursor: number;
  renaming: string | null;
  cut: Set<string>;
  dir: string;
  loaded: boolean;
  /** `large`, `small`, ou `compact` (jalon 16 : icône et nom, sans aperçu). */
  tiles: "large" | "small" | "compact";
  /** Vignettes de Windows (réglage) ; sinon, les icônes seulement. */
  thumbnails: boolean;
  /** Jalon 23 : groupée par date (`entries` est alors `layout.entries`). */
  layout?: Layout | null;
  basis?: DateBasis;
  now?: number;
}>();

const emit = defineEmits<{
  pick: [index: number, mode: "single" | "toggle" | "range"];
  open: [index: number];
  menu: [index: number, x: number, y: number];
  rename: [path: string, name: string];
  cancelRename: [];
  drag: [index: number, e: DragEvent];
  drop: [dest: string, e: DragEvent];
  openTab: [index: number];
  collapse: [key: string];
  expand: [key: string];
}>();

// Dimensions d'une tuile (le cadre de la vignette, puis deux lignes de nom
// et une ligne d'informations). Doivent rester égales aux styles plus bas.
const DIMS = {
  large: { min: 170, frame: 132, height: 206, gap: 12 },
  small: { min: 118, frame: 86, height: 152, gap: 12 },
  // Jalon 16 : beaucoup de fichiers d'un coup, en colonnes, sans aperçu.
  compact: { min: 230, frame: 0, height: 30, gap: 4 },
};
const PAD = 16;
const MARGIN = 2;

const dims = computed(() => DIMS[props.tiles]);
const GAP_OF = computed(() => dims.value.gap);
/** La taille des vignettes demandées : celle du cadre à l'écran (jalon 16). */
const request = computed(() => requestSize(dims.value.frame));
/** Vignettes montrées : réglage, et jamais en vue compacte. */
const showThumbs = computed(() => props.thumbnails && props.tiles !== "compact");

const body = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const width = ref(800);
const height = ref(500);
let observer: ResizeObserver | undefined;

onMounted(() => {
  if (!body.value) return;
  observer = new ResizeObserver(([e]) => {
    width.value = e.contentRect.width;
    height.value = e.contentRect.height;
  });
  observer.observe(body.value);
});
onUnmounted(() => observer?.disconnect());

const columns = computed(() => Math.max(1, Math.floor((width.value - 2 * PAD + GAP_OF.value) / (dims.value.min + GAP_OF.value))));
const tileWidth = computed(() => (width.value - 2 * PAD - (columns.value - 1) * GAP_OF.value) / columns.value);
const rowHeight = computed(() => dims.value.height + GAP_OF.value);
const rows = computed(() => Math.ceil(props.entries.length / columns.value));

const firstRow = computed(() => Math.max(0, Math.floor((scrollTop.value - PAD) / rowHeight.value) - MARGIN));
const lastRow = computed(() => Math.min(rows.value, Math.ceil((scrollTop.value + height.value) / rowHeight.value) + MARGIN));

// --- Jalon 23 : la grille groupée
/** Hauteur d'un en-tête de groupe, et du trait « dernière visite ». */
const HEAD = 36;
const MARK = 26;

/** Les positions de toutes les tuiles et bandes d'une grille groupée. */
const plan = computed(() =>
  props.layout
    ? planGrid(props.layout, {
        columns: columns.value,
        tileWidth: tileWidth.value,
        gap: GAP_OF.value,
        step: rowHeight.value,
        pad: PAD,
        head: HEAD,
        mark: MARK,
      })
    : null,
);

const sheetHeight = computed(() => plan.value?.height ?? rows.value * rowHeight.value + PAD * 2 - GAP_OF.value);

const visible = computed(() => {
  const p = plan.value;
  if (p) {
    const top = scrollTop.value - MARGIN * rowHeight.value;
    const bottom = scrollTop.value + height.value + MARGIN * rowHeight.value;
    const out = [];
    for (let i = firstBelow(p.tiles, top, rowHeight.value); i < p.tiles.length && p.tiles[i].y < bottom; i++) {
      const t = p.tiles[i];
      out.push({ entry: props.entries[i], index: i, x: t.x, y: t.y, row: t.row as EntryRow | null });
    }
    return out.filter((t) => t.entry);
  }
  const from = firstRow.value * columns.value;
  const to = Math.min(props.entries.length, lastRow.value * columns.value);
  return props.entries.slice(from, to).map((entry, i) => {
    const index = from + i;
    const col = index % columns.value;
    const row = Math.floor(index / columns.value);
    return { entry, index, x: PAD + col * (tileWidth.value + GAP_OF.value), y: PAD + row * rowHeight.value, row: null as EntryRow | null };
  });
});

const visibleBands = computed(() => {
  const p = plan.value;
  if (!p) return [];
  const top = scrollTop.value - MARGIN * rowHeight.value;
  const bottom = scrollTop.value + height.value + MARGIN * rowHeight.value;
  return p.bands.filter((b) => b.y + HEAD >= top && b.y < bottom);
});

/** La tuile `delta` rangées plus bas (plus haut si négatif) : voir `gridPlan`. */
function vertical(index: number, delta: number): number {
  return plan.value ? verticalIn(plan.value, index, delta) : index + delta * columns.value;
}

function countLabel(count: number, bytes: number): string {
  return bytes > 0 ? `${count} · ${fmtSize(bytes)}` : String(count);
}

// Les icônes et vignettes des tuiles visibles seulement. Jalon 16 : pendant un
// défilement, on attend qu'il se calme (100 ms sans bouger) avant de demander
// les vignettes, et la demande remplace la précédente : les tuiles seulement
// traversées ne font plus travailler le moteur PDF de Windows.
let settle: number | undefined;
let lastScroll = -Infinity;
function onScroll(e: Event) {
  lastScroll = performance.now();
  scrollTop.value = (e.target as HTMLElement).scrollTop;
}
function askThumbs() {
  settle = undefined;
  const tiles = visible.value;
  wantThumbs(
    showThumbs.value
      ? tiles.filter((t) => t.entry.valid).map((t) => ({ path: t.entry.path, stamp: t.entry.modified }))
      : [],
    request.value,
    "grid",
  );
}
watch(
  [visible, showThumbs, request],
  ([tiles], [before]) => {
    wantIcons(tiles.map((t) => t.entry.icon));
    window.clearTimeout(settle);
    // Premier affichage, changement de dossier ou de taille : tout de suite ;
    // pendant un défilement (moins de 100 ms depuis le dernier) : plus tard.
    const scrolling = performance.now() - lastScroll < 100 && before && before.length > 0;
    if (scrolling) settle = window.setTimeout(askThumbs, 100);
    else askThumbs();
  },
  { immediate: true },
);
onUnmounted(() => window.clearTimeout(settle));

const thumb = (entry: EntryView) =>
  showThumbs.value ? thumbOf(entry.path, request.value, entry.modified) : undefined;
const lost = (entry: EntryView) => thumbFailed(entry.path, request.value, entry.modified);

/** Garde la tuile du curseur visible (clavier). */
function reveal(index: number) {
  const el = body.value;
  if (!el || index < 0) return;
  const placed = plan.value?.tiles[index];
  const top = placed ? placed.y : PAD + Math.floor(index / columns.value) * rowHeight.value;
  if (top - PAD < el.scrollTop) el.scrollTop = top - PAD;
  else if (top + dims.value.height + PAD > el.scrollTop + el.clientHeight)
    el.scrollTop = top + dims.value.height + PAD - el.clientHeight;
}

function toTop() {
  if (body.value) body.value.scrollTop = 0;
}

watch(
  () => props.cursor,
  (i) => reveal(i),
);

// Sélection à la souris : comme la liste (une sélection multiple n'est
// réduite qu'au relâchement, pour permettre de la glisser en entier).
let pendingSingle = -1;

function onDown(e: MouseEvent, index: number) {
  const entry = props.entries[index];
  if (!e.shiftKey && !e.ctrlKey && entry && props.selected.size > 1 && props.selected.has(entry.path)) {
    pendingSingle = index;
    return;
  }
  pendingSingle = -1;
  emit("pick", index, e.shiftKey ? "range" : e.ctrlKey ? "toggle" : "single");
}

function onRelease(index: number) {
  if (pendingSingle === index) emit("pick", index, "single");
  pendingSingle = -1;
}

function onMenu(e: MouseEvent, index: number) {
  e.preventDefault();
  e.stopPropagation();
  emit("menu", index, e.clientX, e.clientY);
}

function onAux(e: MouseEvent, index: number) {
  if (e.button === 1 && props.entries[index]?.dir) {
    e.preventDefault();
    emit("openTab", index);
  }
}

const dropTarget = ref<string | null>(null);

function onOver(e: DragEvent, entry: EntryView | null) {
  const dest = entry ? entry.path : props.dir;
  if (entry && !entry.dir) return;
  if (dnd.over(e, dest)) {
    e.stopPropagation();
    dropTarget.value = dest;
  }
}

function onDrop(e: DragEvent, entry: EntryView | null) {
  const dest = entry ? entry.path : props.dir;
  if (entry && !entry.dir) return;
  dropTarget.value = null;
  if (!dnd.ours(e)) return;
  e.preventDefault();
  e.stopPropagation();
  emit("drop", dest, e);
}

// Renommage dans la tuile : le nom sans l'extension est sélectionné.
const editor = ref<HTMLTextAreaElement[] | null>(null);
const draft = ref("");
let committed = false;

watch(
  () => props.renaming,
  async (path) => {
    if (!path) return;
    const entry = props.entries.find((e) => e.path === path);
    if (!entry) return;
    draft.value = entry.name;
    committed = false;
    await nextTick();
    const input = editor.value?.[0];
    if (!input) return;
    input.focus();
    const dot = entry.dir ? -1 : entry.name.lastIndexOf(".");
    input.setSelectionRange(0, dot > 0 ? dot : entry.name.length);
  },
);

function commit(path: string) {
  if (committed) return;
  committed = true;
  emit("rename", path, draft.value.replace(/[\r\n]+/g, " "));
}

function onEditKey(e: KeyboardEvent, path: string) {
  e.stopPropagation();
  if (e.key === "Enter") {
    e.preventDefault();
    commit(path);
  } else if (e.key === "Escape") {
    e.preventDefault();
    committed = true;
    emit("cancelRename");
  }
}

function meta(entry: EntryView): string {
  // Groupée : la date qui range, en relatif (« il y a 2 h », « hier 14:13 »).
  const when = props.layout ? arrivalLabel(dateOf(entry, props.basis), props.now ?? Date.now()) : date(entry.modified);
  return entry.dir ? when : `${fmtSize(entry.size)}, ${when}`;
}

const freshTitle = computed(() =>
  props.basis === "modified" ? "Modifié depuis ta dernière visite" : "Arrivé depuis ta dernière visite",
);

defineExpose({ reveal, toTop, columns: () => columns.value, vertical });
</script>

<template>
  <div
    ref="body"
    class="grid"
    :class="[tiles, { target: dropTarget === dir }]"
    role="grid"
    :aria-rowcount="rows"
    @scroll="onScroll"
    @contextmenu.prevent="emit('menu', -1, $event.clientX, $event.clientY)"
    @dragover="onOver($event, null)"
    @dragleave.self="dropTarget = null"
    @drop="onDrop($event, null)"
  >
    <div class="sheet" :style="{ height: `${sheetHeight}px` }">
      <template v-for="{ row, y } in visibleBands" :key="row.kind === 'head' ? `h:${row.key}` : 'mark'">
        <!-- Jalon 23 : en-tête de groupe (un clic le replie), comme dans la liste. -->
        <button
          v-if="row.kind === 'head'"
          class="group"
          :class="{ closed: row.collapsed }"
          :style="{ transform: `translateY(${y}px)` }"
          :aria-expanded="!row.collapsed"
          @mousedown.stop
          @click="emit('collapse', row.key)"
        >
          <svg class="chev" viewBox="0 0 10 10" aria-hidden="true"><path d="M2.5 3.5 5 6.5l2.5-3" /></svg>
          <span class="group-label">{{ row.label }}</span>
          <span class="group-count">{{ countLabel(row.count, row.bytes) }}</span>
          <span class="group-rule"></span>
        </button>
        <div v-else-if="row.kind === 'mark'" class="mark" :style="{ transform: `translateY(${y}px)` }">
          <span>dernière visite · {{ date(row.at) }}</span>
        </div>
      </template>
      <div
        v-for="{ entry, index, x, y, row } in visible"
        :key="entry.path"
        class="tile"
        role="gridcell"
        :class="{
          sel: selected.has(entry.path),
          cur: index === cursor,
          dim: entry.hidden || entry.system,
          cut: cut.has(entry.path),
          target: dropTarget === entry.path,
          version: row?.version,
        }"
        :style="{ transform: `translate(${x}px, ${y}px)`, width: `${tileWidth}px` }"
        :aria-selected="selected.has(entry.path)"
        :title="entry.path"
        :draggable="renaming !== entry.path && entry.valid"
        @mousedown.left="onDown($event, index)"
        @mousedown.middle.prevent
        @click="onRelease(index)"
        @auxclick="onAux($event, index)"
        @dblclick="emit('open', index)"
        @contextmenu="onMenu($event, index)"
        @dragstart="(pendingSingle = -1), emit('drag', index, $event)"
        @dragend="dnd.end()"
        @dragover="onOver($event, entry)"
        @dragleave="dropTarget = null"
        @drop="onDrop($event, entry)"
      >
        <div class="frame">
          <img v-if="thumb(entry)?.image && thumb(entry)!.real" class="pic" :src="thumb(entry)!.image!" alt="" decoding="async" @error="lost(entry)" />
          <img v-else-if="thumb(entry)?.image" class="big-icon" :src="thumb(entry)!.image!" alt="" decoding="async" @error="lost(entry)" />
          <img v-else-if="icons.get(entry.icon)?.image" class="icon" :src="icons.get(entry.icon)!.image!" alt="" />
          <svg v-else-if="entry.dir" class="icon folder" viewBox="0 0 20 20" aria-hidden="true">
            <path d="M2.5 5.5a1.5 1.5 0 0 1 1.5-1.5h3.6l1.6 1.8h6.8a1.5 1.5 0 0 1 1.5 1.5v7.2a1.5 1.5 0 0 1-1.5 1.5H4a1.5 1.5 0 0 1-1.5-1.5z" />
          </svg>
          <span v-if="!entry.dir && entry.ext" class="tag" :data-family="family(entry.ext)">{{ entry.ext.slice(0, 5) }}</span>
          <i v-if="row?.fresh" class="fresh" :title="freshTitle"></i>
          <!-- Téléchargement en cours (jalon 22, comme dans la liste). -->
          <span v-if="row?.progress" class="prog" :class="row.progress.state" :title="progressLabel(row.progress, fmtSize)">
            <span :style="{ width: `${(progressRatio(row.progress) ?? 0.15) * 100}%` }"></span>
          </span>
          <button
            v-if="row && row.versions > 0"
            class="versions"
            :title="`${row.versions} autre${row.versions > 1 ? 's' : ''} version${row.versions > 1 ? 's' : ''} de ce fichier`"
            @mousedown.stop
            @dblclick.stop
            @click.stop="emit('expand', row.versionKey)"
          >
            +{{ row.versions }}
          </button>
          <span
            v-if="entry.index.state === 'failed'"
            class="flag"
            :title="indexLabel(entry.index.state, entry.index.reason)"
            aria-label="Illisible pour la recherche"
          ></span>
        </div>
        <textarea
          v-if="renaming === entry.path"
          ref="editor"
          v-model="draft"
          class="edit"
          :rows="tiles === 'compact' ? 1 : 2"
          spellcheck="false"
          aria-label="Nouveau nom"
          @keydown="onEditKey($event, entry.path)"
          @blur="commit(entry.path)"
          @mousedown.stop
          @dblclick.stop
        ></textarea>
        <span v-else class="name">{{ entry.name }}</span>
        <span class="meta">{{ meta(entry) }}</span>
      </div>
    </div>
    <div v-if="loaded && entries.length === 0" class="empty">
      <p class="empty-title">Ce dossier est vide.</p>
      <p class="empty-hint">Colle ou glisse des fichiers ici, ou crée un dossier avec <kbd>Ctrl Maj N</kbd>.</p>
    </div>
  </div>
</template>

<style scoped>
.grid {
  flex: 1;
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  scrollbar-gutter: stable;
  position: relative;
  background: var(--deep);
}

.grid.target {
  box-shadow: inset 0 0 0 2px var(--subject);
}

.sheet {
  position: relative;
}

.tile {
  position: absolute;
  left: 0;
  top: 0;
  height: 206px;
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 8px;
  border-radius: var(--r-tile);
  background: var(--surface);
  border: 1px solid transparent;
  cursor: default;
}

.small .tile {
  height: 152px;
  padding: 6px;
}

.tile:hover {
  border-color: var(--rule-strong);
}

.tile.sel {
  background: var(--sel);
  border-color: color-mix(in srgb, var(--subject) 55%, transparent);
}

.tile.cur {
  box-shadow: 0 0 0 2px var(--subject);
}

.tile.dim {
  opacity: 0.6;
}

.tile.cut {
  opacity: 0.45;
}

.tile.target {
  box-shadow: 0 0 0 2px var(--subject);
  background: var(--sel);
}

.frame {
  position: relative;
  height: 132px;
  flex: none;
  border-radius: 7px;
  background: var(--thumb);
  display: grid;
  place-items: center;
  overflow: hidden;
}

.small .frame {
  height: 86px;
}

/* Une vraie vignette : le contenu du fichier, posé comme une feuille. */
.pic {
  max-width: calc(100% - 12px);
  max-height: calc(100% - 12px);
  object-fit: contain;
  border-radius: 2px;
  box-shadow: 0 1px 3px rgb(0 0 0 / 0.25);
}

/* Pas de vignette : la grande icône de Windows, plus petite que le cadre. */
.big-icon {
  width: 64px;
  height: 64px;
  object-fit: contain;
}

.small .big-icon {
  width: 48px;
  height: 48px;
}

.icon {
  width: 40px;
  height: 40px;
}

.folder {
  fill: var(--folder);
}

.tag {
  position: absolute;
  left: 6px;
  bottom: 6px;
  font: 600 10px / 1 var(--din);
  text-transform: uppercase;
  padding: 3px 5px 2px;
  border-radius: 4px;
  color: #ffffff;
  background: #4b5563;
}

.tag[data-family="pdf"] {
  background: #c4322a;
}

.tag[data-family="office"] {
  background: #2b5cb8;
}

.tag[data-family="code"] {
  background: #23784a;
}

.tag[data-family="image"] {
  background: #7a3fa8;
}

.flag {
  position: absolute;
  right: 7px;
  top: 7px;
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--danger);
  box-shadow: 0 0 0 2px var(--thumb);
}

.name {
  font-weight: 600;
  line-height: 1.3;
  overflow-wrap: anywhere;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  padding: 0 2px;
}

.small .name {
  font-size: var(--t-small);
}

.meta {
  margin-top: auto;
  font: var(--t-xs) / 1.2 var(--din);
  color: var(--text-2);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  padding: 0 2px;
}

.edit {
  resize: none;
  border: 1px solid var(--subject);
  border-radius: 6px;
  padding: 2px 5px;
  background: var(--field);
  font-weight: 600;
  line-height: 1.3;
  outline: none;
  user-select: text;
}

/* Jalon 16 : la vue compacte, une ligne par fichier (icône et nom), en
   colonnes, sans aperçu : beaucoup de fichiers d'un coup. */
.compact .tile {
  height: 30px;
  flex-direction: row;
  align-items: center;
  gap: 8px;
  padding: 0 8px;
  border-radius: 6px;
  background: transparent;
}

.compact .tile.sel {
  background: var(--sel);
}

.compact .frame {
  width: 20px;
  height: 20px;
  border-radius: 0;
  background: none;
  overflow: visible;
}

.compact .icon {
  width: 18px;
  height: 18px;
}

.compact .tag,
.compact .meta {
  display: none;
}

.compact .flag {
  right: -3px;
  top: -2px;
  width: 6px;
  height: 6px;
}

.compact .name {
  flex: 1;
  min-width: 0;
  font-weight: 500;
  display: block;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.compact .edit {
  flex: 1;
  height: 24px;
}

/* Jalon 23 : la grille groupée (en-têtes et trait comme dans la liste). */
.group {
  position: absolute;
  left: 16px;
  right: 16px;
  top: 0;
  height: 30px;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 4px 0;
  border: 0;
  border-radius: var(--r-row);
  background: transparent;
  color: var(--text);
  font: 600 var(--t-body) / 1 var(--din);
  cursor: pointer;
  text-align: left;
}

.group:hover {
  background: var(--hover);
}

.chev {
  width: 10px;
  height: 10px;
  flex: none;
  fill: none;
  stroke: var(--text-2);
  stroke-width: 1.6;
  stroke-linecap: round;
  stroke-linejoin: round;
  transition: transform 0.12s;
}

.group.closed .chev {
  transform: rotate(-90deg);
}

.group-count {
  font: var(--t-small) / 1 var(--ui);
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.group-rule {
  flex: 1;
  height: 1px;
  background: var(--rule);
}

.mark {
  position: absolute;
  left: 16px;
  right: 16px;
  top: 0;
  height: 26px;
  display: flex;
  align-items: center;
  gap: 10px;
  font: var(--t-xs) / 1 var(--din);
  color: var(--new);
  pointer-events: none;
}

.mark::before,
.mark::after {
  content: "";
  flex: 1;
  height: 1px;
  background: var(--new);
  opacity: 0.55;
}

.fresh {
  position: absolute;
  top: 6px;
  left: 6px;
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--new);
  box-shadow: 0 0 0 2px var(--surface);
}

.versions {
  position: absolute;
  right: 6px;
  bottom: 6px;
  height: 18px;
  padding: 0 7px;
  border: 1px solid var(--rule-strong);
  border-radius: 9px;
  background: var(--surface);
  color: var(--text-2);
  font: var(--t-xs) / 1 var(--din);
  cursor: pointer;
}

.versions:hover {
  color: var(--text);
  border-color: var(--text-2);
}

/* La progression d'un téléchargement, en bas de la vignette. */
.prog {
  position: absolute;
  left: 6px;
  right: 6px;
  bottom: 5px;
  z-index: 1;
  height: 4px;
  border-radius: 2px;
  background: color-mix(in srgb, var(--surface) 80%, transparent);
  box-shadow: 0 0 0 1px var(--rule-strong);
  overflow: hidden;
}

.prog > span {
  display: block;
  height: 100%;
  background: var(--accent, var(--new));
}

.prog.paused > span,
.prog.interrupted > span {
  background: var(--text-2);
}

/* Une copie dépliée (« x (1).pdf ») : en retrait. */
.tile.version {
  opacity: 0.78;
}

.empty {
  position: absolute;
  inset: 56px 24px auto;
  text-align: center;
  pointer-events: none;
}

.empty-title {
  margin: 0 0 4px;
  font: 600 var(--t-read) / 1.4 var(--din);
}

.empty-hint {
  margin: 0;
  font-size: var(--t-small);
  color: var(--text-2);
}
</style>
