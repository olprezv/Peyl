<script setup lang="ts">
// La liste d'un dossier. Virtuelle : seules les lignes visibles (plus une
// marge) existent dans la page, ce qui garde un dossier de 20 000 fichiers
// (WinSxS) aussi fluide qu'un dossier de 20. Jalon 11 : icônes de Windows,
// glisser-déposer, clic du milieu (nouvel onglet).
// Jalon 22 : rangée par date d'arrivée (`layout`), la liste montre aussi des
// en-têtes de groupes, une frise, des copies repliées et le trait « dernière
// visite ». Chaque ligne garde la même hauteur : la liste reste virtuelle.
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { family, type EntryView, type SortBy } from "../api";
import * as dnd from "./dnd";
import { date, fullDate, indexLabel, kind, size } from "./format";
import { arrival, arrivalLabel, dateOf, progressLabel, progressRatio, type DateBasis, type GroupMode, type Layout, type Row } from "./groups";
import { icons, want } from "./icons";

const props = defineProps<{
  /** Les éléments montrés, dans l'ordre de l'écran (ceux de `layout` s'il y en a une). */
  entries: EntryView[];
  /** Jalon 22 : rangée par date ; `null` : liste simple, triée par colonne. */
  layout?: Layout | null;
  groupMode?: GroupMode | null;
  /** L'heure de la mise en page (dates relatives : « il y a 2 h »). */
  now?: number;
  /** La date qui range (jalon 23) : arrivée ou modification. */
  basis?: DateBasis;
  selected: Set<string>;
  cursor: number;
  renaming: string | null;
  sort: SortBy;
  descending: boolean;
  /** Éléments coupés (Ctrl+X), en attente d'être collés : affichés pâles. */
  cut: Set<string>;
  /** Le dossier affiché : la cible d'un dépôt sur le fond de la liste. */
  dir: string;
  /** Un dossier est lu (sinon, pas de message « vide » pendant le démarrage). */
  loaded: boolean;
}>();

const emit = defineEmits<{
  pick: [index: number, mode: "single" | "toggle" | "range"];
  open: [index: number];
  /** -1 : menu du fond de la liste. */
  menu: [index: number, x: number, y: number];
  sort: [key: SortBy];
  rename: [path: string, name: string];
  cancelRename: [];
  /** Commence à glisser la ligne `index` (et la sélection si elle en fait partie). */
  drag: [index: number, e: DragEvent];
  /** Dépôt dans le dossier `dest`. */
  drop: [dest: string, e: DragEvent];
  openTab: [index: number];
  /** Jalon 22 : replier ou déplier un groupe (mise en page par date). */
  collapse: [key: string];
  /** Jalon 22 : déplier ou replier des copies, ou un repère de la frise. */
  expand: [key: string];
}>();

// Les lignes affichées. Sans mise en page : une ligne par élément.
const plainRow = (index: number): Row => ({ kind: "entry", index, fresh: false, versions: 0, versionKey: "", version: false, seg: null, stamp: "", progress: null });
const rows = computed<Row[]>(() => props.layout?.rows ?? props.entries.map((_, i) => plainRow(i)));
/** La ligne de chaque élément (pour le garder visible au clavier). */
const rowOf = computed(() => {
  const out = new Int32Array(props.entries.length);
  rows.value.forEach((r, i) => {
    if (r.kind === "entry") out[r.index] = i;
  });
  return out;
});
const journal = computed(() => !!props.layout && props.groupMode === "journal");
const grouped = computed(() => !!props.layout);
const freshTitle = computed(() =>
  props.basis === "modified" ? "Modifié depuis ta dernière visite" : "Arrivé depuis ta dernière visite",
);

function rowKey(r: Row, i: number): string {
  switch (r.kind) {
    case "entry":
      return props.entries[r.index]?.path ?? `e${i}`;
    case "head":
      return `h:${r.key}`;
    case "more":
      return `m:${r.key}`;
    default:
      return `${r.kind}:${i}`;
  }
}

/** Les copies de la ligne `at` sont dépliées (elles la suivent). */
function versionsOpen(at: number): boolean {
  const next = rows.value[at + 1];
  return next?.kind === "entry" && next.version;
}

function countLabel(count: number, bytes: number): string {
  return bytes > 0 ? `${count} · ${size(bytes)}` : String(count);
}

/** La date de la colonne : l'arrivée, rangée par date ; sinon la modification. */
function when(entry: EntryView): string {
  return grouped.value ? arrivalLabel(dateOf(entry, props.basis), props.now ?? Date.now()) : date(entry.modified);
}

function whenTitle(entry: EntryView): string {
  if (!grouped.value) return entry.path;
  return `${entry.path}\nArrivé : ${fullDate(arrival(entry))}\nModifié : ${fullDate(entry.modified)}`;
}

// Hauteur d'une ligne : doit rester égale à `.row { height }` plus bas.
const ROW = 28;
// Marge du haut de la liste : doit rester égale au `padding-top` de `.body`.
const PAD = 4;
const MARGIN = 8;

const body = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const height = ref(400);
let observer: ResizeObserver | undefined;

onMounted(() => {
  if (!body.value) return;
  observer = new ResizeObserver(([e]) => (height.value = e.contentRect.height));
  observer.observe(body.value);
});
onUnmounted(() => observer?.disconnect());

const first = computed(() => Math.max(0, Math.floor(scrollTop.value / ROW) - MARGIN));
const last = computed(() =>
  Math.min(rows.value.length, Math.ceil((scrollTop.value + height.value) / ROW) + MARGIN),
);
const visible = computed(() =>
  rows.value.slice(first.value, last.value).map((row, i) => {
    const at = first.value + i;
    const entry = row.kind === "entry" ? props.entries[row.index] : undefined;
    return { row, at, key: rowKey(row, at), entry, index: row.kind === "entry" ? row.index : -1 };
  }),
);

// Les icônes des lignes visibles seulement : une par extension, groupées.
watch(visible, (list) => want(list.flatMap((v) => (v.entry ? [v.entry.icon] : []))), { immediate: true });

/** Garde la ligne du curseur visible (clavier). */
function reveal(index: number) {
  const el = body.value;
  if (!el || index < 0) return;
  // Les lignes commencent sous la marge du haut de `.body` (PAD), et la
  // dernière garde la marge du bas : la ligne du curseur est toujours entière.
  const top = PAD + (rowOf.value[index] ?? index) * ROW;
  if (top - PAD < el.scrollTop) el.scrollTop = top - PAD;
  else if (top + ROW + PAD > el.scrollTop + el.clientHeight) el.scrollTop = top + ROW + PAD - el.clientHeight;
}

function toTop() {
  if (body.value) body.value.scrollTop = 0;
}

watch(
  () => props.cursor,
  (i) => reveal(i),
);

// Appuyer sur une ligne d'une sélection multiple ne la réduit pas tout de
// suite : c'est peut-être le début d'un glisser de toute la sélection. Le clic
// (relâché sans glisser) la réduira à cette ligne.
let pendingSingle = -1;

function onClick(e: MouseEvent, index: number) {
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

// Survol pendant un glisser : le dossier visé est mis en évidence.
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

// Renommage dans la ligne : le nom sans l'extension est sélectionné, comme
// dans l'Explorateur.
const editor = ref<HTMLInputElement[] | null>(null);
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
  emit("rename", path, draft.value);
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

/** Le type : le nom de Windows s'il est connu (« Document texte »). */
function typeOf(entry: EntryView): string {
  if (entry.dir) return entry.link ? "Lien vers un dossier" : "Dossier";
  return icons.get(entry.icon)?.typeName ?? kind(entry);
}

const columns = computed<Array<{ key: SortBy; label: string; cls: string }>>(() => [
  { key: "name", label: "Nom", cls: "c-name" },
  { key: "modified", label: grouped.value && props.basis !== "modified" ? "Arrivé" : "Modifié", cls: "c-date" },
  { key: "kind", label: "Type", cls: "c-kind" },
  { key: "size", label: "Taille", cls: "c-size" },
]);

defineExpose({ reveal, toTop });
</script>

<template>
  <div class="list" :class="{ grouped, journal }" role="grid" :aria-rowcount="entries.length">
    <div v-if="!journal" class="head" role="row">
      <button
        v-for="c in columns"
        :key="c.key"
        :class="[c.cls, { on: !grouped && sort === c.key }]"
        role="columnheader"
        :disabled="grouped"
        :aria-sort="!grouped && sort === c.key ? (descending ? 'descending' : 'ascending') : 'none'"
        @click="emit('sort', c.key)"
      >
        <span>{{ c.label }}</span>
        <svg v-if="!grouped && sort === c.key" class="arrow" :class="{ down: descending }" viewBox="0 0 10 10" aria-hidden="true">
          <path d="M2 6.5 5 3.5l3 3" />
        </svg>
      </button>
    </div>
    <div
      ref="body"
      class="body"
      :class="{ target: dropTarget === dir }"
      @scroll="scrollTop = ($event.target as HTMLElement).scrollTop"
      @contextmenu.prevent="emit('menu', -1, $event.clientX, $event.clientY)"
      @dragover="onOver($event, null)"
      @dragleave.self="dropTarget = null"
      @drop="onDrop($event, null)"
    >
      <div class="sheet" :style="{ height: `${rows.length * ROW}px` }">
        <template v-for="{ row, at, key, entry, index } in visible" :key="key">
        <!-- En-tête de groupe : un clic le replie ou le déplie. -->
        <button
          v-if="row.kind === 'head'"
          class="group"
          :class="{ closed: row.collapsed }"
          :style="{ transform: `translateY(${at * ROW}px)` }"
          :aria-expanded="!row.collapsed"
          @click="emit('collapse', row.key)"
        >
          <svg class="chev" viewBox="0 0 10 10" aria-hidden="true"><path d="M2.5 3.5 5 6.5l2.5-3" /></svg>
          <span class="group-label">{{ row.label }}</span>
          <span class="group-count">{{ countLabel(row.count, row.bytes) }}</span>
          <span class="group-rule"></span>
        </button>
        <div v-else-if="row.kind === 'mark'" class="mark" :style="{ transform: `translateY(${at * ROW}px)` }">
          <span>dernière visite · {{ date(row.at) }}</span>
        </div>
        <div v-else-if="row.kind === 'pad'" class="pad" :style="{ transform: `translateY(${at * ROW}px)` }"><span class="rail"></span></div>
        <div v-else-if="row.kind === 'more'" class="pad more" :style="{ transform: `translateY(${at * ROW}px)` }">
          <span class="rail"></span>
          <button class="more-link" @click="emit('expand', row.key)">
            + {{ row.hidden }} autre{{ row.hidden > 1 ? "s" : "" }} · {{ size(row.bytes) }} — <span>tout voir</span>
          </button>
        </div>
        <div
          v-else-if="entry && row.kind === 'entry'"
          class="row"
          role="row"
          :class="{
            sel: selected.has(entry.path),
            cur: index === cursor,
            dim: entry.hidden || entry.system,
            cut: cut.has(entry.path),
            target: dropTarget === entry.path,
            version: row.version,
            start: !!row.seg,
            old: !!row.seg && !row.seg.key.startsWith('d') && row.seg.key !== 'partial',
          }"
          :style="{ transform: `translateY(${at * ROW}px)` }"
          :aria-selected="selected.has(entry.path)"
          :title="whenTitle(entry)"
          :draggable="renaming !== entry.path && entry.valid"
          @mousedown.left="onClick($event, index)"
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
          <template v-if="journal">
            <span class="c-seg">
              <span v-if="row.seg" class="seg-label">
                <b>{{ row.seg.big }}</b>
                <small>{{ row.seg.small }}</small>
              </span>
            </span>
            <span class="rail"></span>
            <span class="c-stamp">
              {{ row.stamp }}
              <i v-if="row.fresh" class="fresh" :title="freshTitle"></i>
            </span>
          </template>
          <span class="c-name">
            <i v-if="row.fresh && !journal" class="fresh" :title="freshTitle"></i>
            <img v-if="icons.get(entry.icon)?.image" class="ico" :src="icons.get(entry.icon)!.image!" alt="" />
            <svg v-else-if="entry.dir" class="ico folder" viewBox="0 0 20 20" aria-hidden="true">
              <path d="M2.5 5.5a1.5 1.5 0 0 1 1.5-1.5h3.6l1.6 1.8h6.8a1.5 1.5 0 0 1 1.5 1.5v7.2a1.5 1.5 0 0 1-1.5 1.5H4a1.5 1.5 0 0 1-1.5-1.5z" />
            </svg>
            <span v-else class="ico ext" :data-family="family(entry.ext)">{{ entry.ext.slice(0, 4) || "·" }}</span>
            <input
              v-if="renaming === entry.path"
              ref="editor"
              v-model="draft"
              class="edit"
              spellcheck="false"
              aria-label="Nouveau nom"
              @keydown="onEditKey($event, entry.path)"
              @blur="commit(entry.path)"
              @mousedown.stop
              @dblclick.stop
            />
            <span v-else class="label">{{ entry.name }}</span>
            <button
              v-if="row.versions > 0"
              class="versions"
              :class="{ open: versionsOpen(at) }"
              :aria-expanded="versionsOpen(at)"
              title="D'autres copies de ce nom : « (1) », « (2) »…"
              @mousedown.stop
              @dblclick.stop
              @click.stop="emit('expand', row.versionKey)"
            >
              + {{ row.versions }} version{{ row.versions > 1 ? "s" : "" }}
            </button>
            <span v-if="entry.link" class="badge" title="Lien vers un autre dossier (non suivi par l'index)">lien</span>
            <span
              v-if="entry.index.state === 'failed'"
              class="flag"
              :title="indexLabel(entry.index.state, entry.index.reason)"
              aria-label="Illisible pour la recherche"
            ></span>
            <span v-if="journal && row.progress" class="prog-text" :class="row.progress.state">{{ progressLabel(row.progress, size) }}</span>
          </span>
          <template v-if="!journal">
            <!-- En cours : ce qui est reçu, ce qui reste, à la place de la date et du type. -->
            <span v-if="row.progress" class="c-prog prog-text" :class="row.progress.state">{{ progressLabel(row.progress, size) }}</span>
            <template v-else>
              <span class="c-date">{{ when(entry) }}</span>
              <span class="c-kind">{{ typeOf(entry) }}</span>
            </template>
          </template>
          <span class="c-size">{{ entry.dir ? "" : size(row.progress ? Math.max(row.progress.received, entry.size) : entry.size) }}</span>
          <i
            v-if="row.progress"
            class="prog"
            :class="[row.progress.state, { unknown: progressRatio(row.progress) === null }]"
            :style="{ '--p': `${(progressRatio(row.progress) ?? 0) * 100}%` }"
            aria-hidden="true"
          ></i>
        </div>
        </template>
      </div>
      <div v-if="loaded && entries.length === 0" class="empty">
        <p class="empty-title">Ce dossier est vide.</p>
        <p class="empty-hint">Colle ou glisse des fichiers ici, ou crée un dossier avec <kbd>Ctrl Maj N</kbd>.</p>
      </div>
    </div>
  </div>
</template>

<style scoped>
/* La liste mesure sa propre largeur : les colonnes s'adaptent à la place
   qu'il lui reste (volets ouverts ou fermés), pas à celle de la fenêtre. */
.list {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  container-type: inline-size;
  background: var(--surface);
}

.head,
.row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 128px 168px 84px;
  align-items: center;
}

.head {
  height: 30px;
  margin: 0 8px;
  border-bottom: 1px solid var(--rule);
  /* La même gouttière que la barre de défilement de `.body` : les en-têtes
     restent au-dessus de leurs colonnes, que la liste défile ou non. */
  overflow: hidden;
  scrollbar-gutter: stable;
}

.head button {
  height: 100%;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 4px;
  border: 0;
  border-radius: 0;
  background: transparent;
  padding: 0 10px;
  font: var(--t-small) / 1 var(--din);
  color: var(--text-2);
  cursor: pointer;
  white-space: nowrap;
}

/* Un filet entre les en-têtes, là où l'on attend une colonne. */
.head button + button {
  box-shadow: inset 1px 0 0 var(--rule);
}

.head button:hover {
  color: var(--text);
  background: var(--hover);
}

.head button.on {
  color: var(--text);
}

.head .c-size {
  justify-content: flex-end;
}

.arrow {
  width: 9px;
  height: 9px;
  flex: none;
  fill: none;
  stroke: var(--accent);
  stroke-width: 1.6;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.arrow.down {
  transform: rotate(180deg);
}

.body {
  flex: 1;
  min-height: 0;
  overflow: auto;
  scrollbar-gutter: stable;
  padding: 4px 8px 8px;
  position: relative;
}

.body.target {
  box-shadow: inset 0 0 0 2px var(--accent);
}

.sheet {
  position: relative;
}

.row {
  position: absolute;
  left: 0;
  right: 0;
  height: 28px;
  border-radius: var(--r-row);
  cursor: default;
}

.row:hover {
  background: var(--hover);
}

.row > span {
  padding: 0 10px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.row.sel {
  background: var(--sel);
}

/* Le curseur du clavier : un cadre fin, distinct de la sélection. */
.row.cur {
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--subject) 60%, transparent);
}

.row.dim {
  opacity: 0.6;
}

/* Coupé (Ctrl+X), en attente d'être collé : pâli et en italique. */
.row.cut {
  opacity: 0.5;
  font-style: italic;
}

.row.target {
  background: var(--sel);
  box-shadow: inset 0 0 0 2px var(--accent);
}

.c-name {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.c-date,
.c-size {
  font: var(--t-small) / 1 var(--din);
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.c-kind {
  font-size: var(--t-small);
  color: var(--text-2);
}

.c-size {
  text-align: right;
}

.ico {
  flex: none;
  width: 18px;
  height: 18px;
}

.folder {
  fill: var(--folder);
}

/* Sans icône de Windows : une étiquette d'extension, de la couleur de sa famille. */
.ext {
  width: 26px;
  height: 16px;
  font: 600 9px / 15px var(--din);
  text-align: center;
  text-transform: uppercase;
  border-radius: 3px;
  color: var(--text-2);
  border: 1px solid currentColor;
}

.ext[data-family="pdf"] {
  color: var(--f-pdf);
}

.ext[data-family="office"] {
  color: var(--f-office);
}

.ext[data-family="code"] {
  color: var(--f-code);
}

.ext[data-family="image"] {
  color: var(--f-image);
}

.badge {
  flex: none;
  font: var(--t-xs) / 14px var(--din);
  color: var(--text-2);
  border: 1px solid var(--rule-strong);
  border-radius: 3px;
  padding: 0 4px;
}

/* Seul l'échec de l'index se voit dans la liste ; le reste est dans l'aperçu. */
.flag {
  flex: none;
  width: 6px;
  height: 6px;
  margin-left: auto;
  border-radius: 50%;
  background: var(--danger);
}

.edit {
  flex: 1;
  min-width: 0;
  height: 24px;
  border: 1px solid var(--accent);
  border-radius: var(--r-row);
  padding: 0 6px;
  background: var(--surface);
  font-style: normal;
  outline: none;
  user-select: text;
}

/* --- Jalon 22 : rangée par date d'arrivée */
.head button:disabled {
  cursor: default;
}

.head button:disabled:hover {
  background: transparent;
  color: var(--text-2);
}

/* Les éléments d'un groupe, en retrait sous son en-tête. */
.grouped:not(.journal) .row .c-name {
  padding-left: 26px;
}

.grouped:not(.journal) .row.version .c-name {
  padding-left: 52px;
}

.row.version .label {
  color: var(--text-2);
}

.group {
  position: absolute;
  left: 0;
  right: 0;
  height: 28px;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 10px 0;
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

/* Le trait « dernière visite ». */
.mark {
  position: absolute;
  left: 0;
  right: 0;
  height: 28px;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 10px;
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
  flex: none;
  width: 6px;
  height: 6px;
  margin-left: -14px;
  border-radius: 50%;
  background: var(--new);
}

.versions {
  flex: none;
  height: 18px;
  padding: 0 8px;
  border: 1px solid var(--rule-strong);
  border-radius: 9px;
  background: transparent;
  color: var(--text-2);
  font: var(--t-xs) / 16px var(--din);
  cursor: pointer;
}

.versions:hover,
.versions.open {
  color: var(--text);
  border-color: var(--accent);
}

/* La frise : repère du jour, rail, heure, nom, taille. */
.journal .row,
.journal .pad {
  grid-template-columns: 104px 24px 58px minmax(0, 1fr) 84px;
}

.pad {
  position: absolute;
  left: 0;
  right: 0;
  height: 28px;
  display: grid;
  align-items: center;
  pointer-events: none;
}

.pad .rail {
  grid-column: 2;
}

.more-link {
  grid-column: 3 / 5;
  justify-self: start;
  pointer-events: auto;
  border: 0;
  background: transparent;
  padding: 0 10px;
  color: var(--text-2);
  font-size: var(--t-small);
  cursor: pointer;
}

.more-link span {
  color: var(--accent);
}

/* Le repère déborde sur la ligne suivante (deux lignes de texte), sans
   agrandir la sienne : il est placé hors du flux de la grille. */
.journal .row > .c-seg {
  position: relative;
  align-self: stretch;
  overflow: visible;
  padding: 0;
  pointer-events: none;
}

.seg-label {
  position: absolute;
  top: 4px;
  right: 4px;
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 3px;
}

.journal .c-stamp {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 4px;
  overflow: visible;
}

.journal .fresh {
  margin: 0;
}

.c-seg b {
  font: 600 20px / 1 var(--din);
  color: var(--text);
}

.c-seg small {
  font: 600 10px / 1.1 var(--din);
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--text-2);
  white-space: nowrap;
}

.row.old .c-seg b {
  font-size: 14px;
}

/* Le rail : un trait vertical continu, un point au début de chaque repère. */
.rail {
  position: relative;
  align-self: stretch;
  padding: 0;
}

.rail::before {
  content: "";
  position: absolute;
  left: 11px;
  top: 0;
  bottom: 0;
  width: 2px;
  background: var(--rule-strong);
}

.row.start .rail::after {
  content: "";
  position: absolute;
  left: 7px;
  top: 9px;
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: var(--accent);
}

.row.start.old .rail::after {
  background: var(--rule-strong);
}

.c-stamp {
  font: var(--t-small) / 1 var(--din);
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

/* Téléchargement en cours : le texte prend la place de la date et du type, une
   barre fine court sous la ligne. */
.c-prog {
  grid-column: span 2;
}

.prog-text {
  font: var(--t-small) / 1 var(--din);
  color: var(--accent);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.prog-text.paused,
.prog-text.interrupted {
  color: var(--text-2);
}

.c-name .prog-text {
  margin-left: auto;
  flex: none;
  max-width: 55%;
}

.prog {
  position: absolute;
  left: 36px;
  right: 10px;
  bottom: 2px;
  height: 2px;
  border-radius: 1px;
  background: color-mix(in srgb, var(--accent) 18%, transparent);
  overflow: hidden;
  pointer-events: none;
}

.journal .prog {
  left: 190px;
}

.prog::after {
  content: "";
  position: absolute;
  left: 0;
  top: 0;
  bottom: 0;
  width: var(--p);
  background: var(--accent);
}

.prog.paused::after,
.prog.interrupted::after {
  background: var(--text-2);
}

/* Taille totale inconnue : un trait qui glisse. */
.prog.unknown::after {
  width: 30%;
  animation: slide 1.6s ease-in-out infinite;
}

@keyframes slide {
  from {
    left: -30%;
  }
  to {
    left: 100%;
  }
}

@media (prefers-reduced-motion: reduce) {
  .prog.unknown::after {
    animation: none;
    width: 100%;
    opacity: 0.4;
  }
}

.empty {
  position: absolute;
  inset: 48px 24px auto;
  text-align: center;
  pointer-events: none;
}

.empty-title {
  margin: 0 0 4px;
  font: 600 var(--t-read) / 1.4 var(--ui-display);
}

.empty-hint {
  margin: 0;
  font-size: var(--t-small);
  color: var(--text-2);
}

@container (max-width: 640px) {
  .head,
  .row {
    grid-template-columns: minmax(0, 1fr) 118px 78px;
  }

  .head .c-kind,
  .row .c-kind {
    display: none;
  }
}

@container (max-width: 420px) {
  .head,
  .row {
    grid-template-columns: minmax(0, 1fr) 72px;
  }

  .head .c-date,
  .row .c-date {
    display: none;
  }
}
</style>
