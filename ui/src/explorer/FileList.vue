<script setup lang="ts">
// La liste d'un dossier. Virtuelle : seules les lignes visibles (plus une
// marge) existent dans la page, ce qui garde un dossier de 20 000 fichiers
// (WinSxS) aussi fluide qu'un dossier de 20.
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import type { EntryView, SortBy } from "../api";
import { date, indexLabel, kind, size } from "./format";

const props = defineProps<{
  entries: EntryView[];
  selected: Set<string>;
  cursor: number;
  renaming: string | null;
  sort: SortBy;
  descending: boolean;
}>();

const emit = defineEmits<{
  pick: [index: number, mode: "single" | "toggle" | "range"];
  open: [index: number];
  menu: [index: number, x: number, y: number];
  sort: [key: SortBy];
  rename: [path: string, name: string];
  cancelRename: [];
}>();

const ROW = 30;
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

/** Garde la ligne du curseur visible (clavier). */
function reveal(index: number) {
  const el = body.value;
  if (!el || index < 0) return;
  const top = index * ROW;
  if (top < el.scrollTop) el.scrollTop = top;
  else if (top + ROW > el.scrollTop + el.clientHeight) el.scrollTop = top + ROW - el.clientHeight;
}

function toTop() {
  if (body.value) body.value.scrollTop = 0;
}

watch(
  () => props.cursor,
  (i) => reveal(i),
);

function onClick(e: MouseEvent, index: number) {
  emit("pick", index, e.shiftKey ? "range" : e.ctrlKey ? "toggle" : "single");
}

function onMenu(e: MouseEvent, index: number) {
  e.preventDefault();
  emit("menu", index, e.clientX, e.clientY);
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
        {{ c.label }}<span v-if="sort === c.key" class="arrow" aria-hidden="true">{{ descending ? "↓" : "↑" }}</span>
      </button>
    </div>
    <div ref="body" class="body" @scroll="scrollTop = ($event.target as HTMLElement).scrollTop">
      <div :style="{ height: `${entries.length * ROW}px`, position: 'relative' }">
        <div
          v-for="{ entry, index } in visible"
          :key="entry.path"
          class="row"
          role="row"
          :class="{ sel: selected.has(entry.path), cur: index === cursor, dim: entry.hidden || entry.system }"
          :style="{ transform: `translateY(${index * ROW}px)` }"
          :aria-selected="selected.has(entry.path)"
          :title="entry.path"
          @mousedown.left="onClick($event, index)"
          @dblclick="emit('open', index)"
          @contextmenu="onMenu($event, index)"
        >
          <span class="c-name">
            <svg v-if="entry.dir" class="ico folder" viewBox="0 0 20 20" aria-hidden="true">
              <path d="M2.5 5.5a1.5 1.5 0 0 1 1.5-1.5h3.6l1.6 1.8h6.8a1.5 1.5 0 0 1 1.5 1.5v7.2a1.5 1.5 0 0 1-1.5 1.5H4a1.5 1.5 0 0 1-1.5-1.5z" />
            </svg>
            <span v-else class="ico ext" :data-ext="entry.ext">{{ entry.ext.slice(0, 4) || "·" }}</span>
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
            <span v-if="entry.link" class="badge" title="Lien (non suivi par l'index)">lien</span>
            <span
              class="dot"
              :data-state="entry.index.state"
              :title="indexLabel(entry.index.state, entry.index.reason)"
              aria-hidden="true"
            ></span>
          </span>
          <span class="c-date">{{ date(entry.modified) }}</span>
          <span class="c-kind">{{ kind(entry) }}</span>
          <span class="c-size">{{ entry.dir ? "" : size(entry.size) }}</span>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.list {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.head,
.row {
  display: grid;
  grid-template-columns: minmax(180px, 1fr) 150px 170px 90px;
  align-items: center;
}

.head {
  border-bottom: 1px solid var(--line);
  padding: 0 8px;
}

.head button {
  border: 0;
  background: transparent;
  text-align: left;
  padding: 6px 8px;
  font-size: var(--t-small);
  color: var(--muted);
  cursor: pointer;
  white-space: nowrap;
}

.head button:hover,
.head button.on {
  color: var(--graphite);
}

.head .c-size {
  text-align: right;
}

.arrow {
  margin-left: 4px;
  color: var(--amber);
}

.body {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: 0 8px;
}

.row {
  position: absolute;
  left: 0;
  right: 0;
  height: 30px;
  border-radius: 6px;
  cursor: default;
}

.row > span {
  padding: 0 8px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.row.sel {
  background: var(--row-active);
}

.row.cur {
  box-shadow: inset 3px 0 0 var(--amber);
}

.row.dim {
  opacity: 0.6;
}

.c-name {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.label {
  overflow: hidden;
  text-overflow: ellipsis;
}

.c-date,
.c-kind,
.c-size {
  font-size: var(--t-small);
  color: var(--muted);
}

.c-size {
  text-align: right;
  font-variant-numeric: tabular-nums;
}

.ico {
  flex: none;
}

.folder {
  width: 18px;
  height: 18px;
  fill: var(--amber);
  opacity: 0.85;
}

.ext {
  width: 30px;
  font: 600 9px / 16px var(--ui);
  text-align: center;
  text-transform: uppercase;
  border-radius: 3px;
  color: var(--muted);
  background: var(--paper);
  border: 1px solid var(--line);
}

.ext[data-ext="pdf"] {
  color: #b4372f;
}

.ext[data-ext="docx"],
.ext[data-ext="pptx"] {
  color: #2f62b4;
}

.badge {
  flex: none;
  font-size: 10px;
  color: var(--muted);
  border: 1px solid var(--line);
  border-radius: 3px;
  padding: 0 4px;
}

/* L'état d'index : un point discret, plein si cherchable. */
.dot {
  flex: none;
  width: 7px;
  height: 7px;
  margin-left: auto;
  border-radius: 50%;
}

.dot[data-state="indexed"] {
  background: var(--amber);
}

.dot[data-state="pending"] {
  border: 1.5px solid var(--amber);
}

.dot[data-state="failed"] {
  background: var(--danger);
}

.edit {
  flex: 1;
  min-width: 0;
  border: 1px solid var(--focus);
  border-radius: 4px;
  padding: 2px 6px;
  background: var(--panel);
  outline: none;
  user-select: text;
}

@media (prefers-color-scheme: dark) {
  .ext[data-ext="pdf"] {
    color: #f08a80;
  }

  .ext[data-ext="docx"],
  .ext[data-ext="pptx"] {
    color: #8fb0ff;
  }
}

@media (max-width: 820px) {
  .head,
  .row {
    grid-template-columns: minmax(160px, 1fr) 130px 80px;
  }

  .c-kind {
    display: none;
  }
}
</style>
