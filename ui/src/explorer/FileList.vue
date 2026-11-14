<script setup lang="ts">
// La liste d'un dossier. Virtuelle : seules les lignes visibles (plus une
// marge) existent dans la page, ce qui garde un dossier de 20 000 fichiers
// (WinSxS) aussi fluide qu'un dossier de 20. Jalon 11 : icônes de Windows,
// glisser-déposer, clic du milieu (nouvel onglet).
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { family, type EntryView, type SortBy } from "../api";
import * as dnd from "./dnd";
import { date, indexLabel, kind, size } from "./format";
import { icons, want } from "./icons";

const props = defineProps<{
  entries: EntryView[];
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
}>();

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
  Math.min(props.entries.length, Math.ceil((scrollTop.value + height.value) / ROW) + MARGIN),
);
const visible = computed(() =>
  props.entries.slice(first.value, last.value).map((entry, i) => ({ entry, index: first.value + i })),
);

// Les icônes des lignes visibles seulement : une par extension, groupées.
watch(visible, (rows) => want(rows.map((r) => r.entry.icon)), { immediate: true });

/** Garde la ligne du curseur visible (clavier). */
function reveal(index: number) {
  const el = body.value;
  if (!el || index < 0) return;
  // Les lignes commencent sous la marge du haut de `.body` (PAD), et la
  // dernière garde la marge du bas : la ligne du curseur est toujours entière.
  const top = PAD + index * ROW;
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

const columns: Array<{ key: SortBy; label: string; cls: string }> = [
  { key: "name", label: "Nom", cls: "c-name" },
  { key: "modified", label: "Modifié", cls: "c-date" },
  { key: "kind", label: "Type", cls: "c-kind" },
  { key: "size", label: "Taille", cls: "c-size" },
];

defineExpose({ reveal, toTop });
</script>

<template>
  <div class="list" role="grid" :aria-rowcount="entries.length">
    <div class="head" role="row">
      <button
        v-for="c in columns"
        :key="c.key"
        :class="[c.cls, { on: sort === c.key }]"
        role="columnheader"
        :aria-sort="sort === c.key ? (descending ? 'descending' : 'ascending') : 'none'"
        @click="emit('sort', c.key)"
      >
        <span>{{ c.label }}</span>
        <svg v-if="sort === c.key" class="arrow" :class="{ down: descending }" viewBox="0 0 10 10" aria-hidden="true">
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
      <div class="sheet" :style="{ height: `${entries.length * ROW}px` }">
        <div
          v-for="{ entry, index } in visible"
          :key="entry.path"
          class="row"
          role="row"
          :class="{
            sel: selected.has(entry.path),
            cur: index === cursor,
            dim: entry.hidden || entry.system,
            cut: cut.has(entry.path),
            target: dropTarget === entry.path,
          }"
          :style="{ transform: `translateY(${index * ROW}px)` }"
          :aria-selected="selected.has(entry.path)"
          :title="entry.path"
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
          <span class="c-name">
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
            <span v-if="entry.link" class="badge" title="Lien vers un autre dossier (non suivi par l'index)">lien</span>
            <span
              v-if="entry.index.state === 'failed'"
              class="flag"
              :title="indexLabel(entry.index.state, entry.index.reason)"
              aria-label="Illisible pour la recherche"
            ></span>
          </span>
          <span class="c-date">{{ date(entry.modified) }}</span>
          <span class="c-kind">{{ typeOf(entry) }}</span>
          <span class="c-size">{{ entry.dir ? "" : size(entry.size) }}</span>
        </div>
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
