<script setup lang="ts">
// La Corbeille dans l'explorateur (jalon 18) : ce qui y est, d'où ça vient,
// et « Restaurer ». Jamais de « vider », jamais de suppression définitive.
// La liste reprend la liste détaillée des dossiers (FileList.vue) : mêmes
// lignes, mêmes en-têtes, mêmes icônes de Windows ; elle est virtuelle aussi
// (une Corbeille peut garder des milliers d'éléments).
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { bin, family, type BinItemView, type BinView, type RestoredView } from "../api";
import { date, fullDate, size } from "./format";
import { icons, want } from "./icons";

const emit = defineEmits<{
  /** Retour à l'accueil. */
  close: [];
  /** Va au dossier d'un élément restauré, l'élément sélectionné. */
  reveal: [path: string];
  say: [text: string, error: boolean];
}>();

const view = ref<BinView | null>(null);
const loading = ref(false);
const busy = ref(false);
const selected = ref(new Set<string>());
const cursor = ref(-1);
let anchor = -1;
/** Le compte rendu de la dernière restauration (noms changés, échecs). */
const report = ref<RestoredView[] | null>(null);

type Key = "name" | "folder" | "deleted" | "size";
const sort = ref<Key>("deleted");
const descending = ref(true);

const collator = new Intl.Collator("fr-FR", { numeric: true, sensitivity: "base" });
const items = computed<BinItemView[]>(() => {
  const all = [...(view.value?.items ?? [])];
  const k = sort.value;
  const sign = descending.value ? -1 : 1;
  all.sort((a, b) => {
    const d =
      k === "name" ? collator.compare(a.name, b.name)
      : k === "folder" ? collator.compare(a.folder, b.folder)
      : k === "size" ? a.size - b.size
      : a.deleted - b.deleted;
    return sign * (d || collator.compare(a.name, b.name));
  });
  return all;
});

const total = computed(() => (view.value?.items ?? []).reduce((s, i) => s + i.size, 0));
const chosen = computed(() => items.value.filter((i) => selected.value.has(i.id)));

async function load() {
  loading.value = true;
  try {
    const next = await bin.list();
    view.value = next;
    const alive = new Set(next.items.map((i) => i.id));
    selected.value = new Set([...selected.value].filter((id) => alive.has(id)));
    cursor.value = Math.min(cursor.value, next.items.length - 1);
  } catch (e) {
    emit("say", String(e), true);
  } finally {
    loading.value = false;
  }
}

function plural(n: number, word: string): string {
  return `${n.toLocaleString("fr-FR")} ${word}${n > 1 ? "s" : ""}`;
}

async function restore() {
  const ids = chosen.value.map((i) => i.id);
  if (!ids.length || busy.value) return;
  busy.value = true;
  try {
    const done = await bin.restore(ids);
    const ok = done.filter((r) => !r.error);
    const failed = done.length - ok.length;
    report.value = done.some((r) => r.error || r.renamed || r.recreated) ? done : null;
    lastTarget.value = ok.length === 1 ? ok[0].target : null;
    if (failed) emit("say", `${plural(ok.length, "élément")} restauré${ok.length > 1 ? "s" : ""}, ${failed} non : voir le détail.`, true);
    else emit("say", `${plural(ok.length, "élément")} restauré${ok.length > 1 ? "s" : ""} à leur emplacement d'origine.`, false);
    selected.value = new Set();
  } catch (e) {
    emit("say", String(e), true);
  } finally {
    busy.value = false;
    await load();
  }
}

const lastTarget = ref<string | null>(null);

async function openInWindows() {
  try {
    await bin.openInWindows();
  } catch (e) {
    emit("say", String(e), true);
  }
}

function setSort(key: Key) {
  if (sort.value === key) descending.value = !descending.value;
  else {
    sort.value = key;
    descending.value = key === "deleted" || key === "size";
  }
}

// --- Sélection, comme dans la liste d'un dossier
function pick(index: number, mode: "single" | "toggle" | "range") {
  const item = items.value[index];
  if (!item) return;
  if (mode === "range" && anchor >= 0) {
    const [a, b] = anchor < index ? [anchor, index] : [index, anchor];
    selected.value = new Set(items.value.slice(a, b + 1).map((i) => i.id));
  } else if (mode === "toggle") {
    const next = new Set(selected.value);
    if (next.has(item.id)) next.delete(item.id);
    else next.add(item.id);
    selected.value = next;
    anchor = index;
  } else {
    selected.value = new Set([item.id]);
    anchor = index;
  }
  cursor.value = index;
}

function move(delta: number, extend: boolean) {
  const n = items.value.length;
  if (!n) return;
  const next = Math.max(0, Math.min(n - 1, (cursor.value < 0 ? -1 : cursor.value) + delta));
  if (extend) {
    if (anchor < 0) anchor = Math.max(0, cursor.value);
    const [a, b] = anchor < next ? [anchor, next] : [next, anchor];
    selected.value = new Set(items.value.slice(a, b + 1).map((i) => i.id));
    cursor.value = next;
  } else pick(next, "single");
}

function onKey(e: KeyboardEvent) {
  const k = e.key;
  const handled = (() => {
    if (e.altKey) return k === "ArrowLeft" || k === "Home" ? (emit("close"), true) : false;
    if (e.ctrlKey && (k === "a" || k === "A")) return (selected.value = new Set(items.value.map((i) => i.id))), true;
    if (e.ctrlKey) return false;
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
        return move(-items.value.length, e.shiftKey), true;
      case "End":
        return move(items.value.length, e.shiftKey), true;
      case "Enter":
        return void restore(), true;
      case "Backspace":
        return emit("close"), true;
      case "Escape":
        if (selected.value.size) selected.value = new Set();
        else emit("close");
        return true;
      case "F5":
        return void load(), true;
    }
    return false;
  })();
  if (handled) {
    e.preventDefault();
    e.stopPropagation();
  }
}

// --- Liste virtuelle (mêmes mesures que FileList.vue)
const ROW = 28;
const PAD = 4;
const MARGIN = 8;
const body = ref<HTMLElement | null>(null);
const root = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const height = ref(400);
let observer: ResizeObserver | undefined;

onMounted(() => {
  void load();
  root.value?.focus();
  if (!body.value) return;
  observer = new ResizeObserver(([e]) => (height.value = e.contentRect.height));
  observer.observe(body.value);
});
onUnmounted(() => observer?.disconnect());

const first = computed(() => Math.max(0, Math.floor(scrollTop.value / ROW) - MARGIN));
const last = computed(() => Math.min(items.value.length, Math.ceil((scrollTop.value + height.value) / ROW) + MARGIN));
const visible = computed(() => items.value.slice(first.value, last.value).map((item, i) => ({ item, index: first.value + i })));
watch(visible, (rows) => want(rows.map((r) => r.item.icon)), { immediate: true });

watch(cursor, (index) =>
  nextTick(() => {
    const el = body.value;
    if (!el || index < 0) return;
    const top = PAD + index * ROW;
    if (top - PAD < el.scrollTop) el.scrollTop = top - PAD;
    else if (top + ROW + PAD > el.scrollTop + el.clientHeight) el.scrollTop = top + ROW + PAD - el.clientHeight;
  }),
);

const columns: Array<{ key: Key; label: string; cls: string }> = [
  { key: "name", label: "Nom", cls: "c-name" },
  { key: "folder", label: "Emplacement d'origine", cls: "c-folder" },
  { key: "deleted", label: "Supprimé", cls: "c-date" },
  { key: "size", label: "Taille", cls: "c-size" },
];

const failures = computed(() => (report.value ?? []).filter((r) => r.error));
const moved = computed(() => (report.value ?? []).filter((r) => !r.error && (r.renamed || r.recreated)));
</script>

<template>
  <div ref="root" class="bin-view" tabindex="-1" @keydown="onKey">
    <div class="bar">
      <button class="link back" title="Retour à l'accueil (Échap)" @click="emit('close')">
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M7.5 2.5 4 6l3.5 3.5" /></svg>
        Accueil
      </button>
      <h2>Corbeille</h2>
      <span v-if="view" class="hint">
        {{ plural(view.items.length, "élément") }}<template v-if="view.items.length"> · {{ size(total) }}</template>
        <template v-if="view.drives.length > 1"> · lecteurs {{ view.drives.join(", ") }}</template>
      </span>
      <span v-if="loading" class="pulse" aria-hidden="true"></span>
      <span class="spacer"></span>
      <button class="secondary" title="Ouvrir la Corbeille dans l'Explorateur de Windows" @click="openInWindows">Ouvrir dans Windows</button>
      <button class="primary" :disabled="!chosen.length || busy" title="Remettre à l'emplacement d'origine (Entrée)" @click="restore">
        {{ chosen.length > 1 ? `Restaurer les ${chosen.length}` : "Restaurer" }}
      </button>
    </div>
    <p class="rule-note">
      « Restaurer » remet chaque élément à son emplacement d'origine, en recréant le dossier s'il n'existe plus.
      Si le nom y est déjà pris, rien n'est écrasé : l'élément revient sous « nom (2) ».
    </p>

    <div v-if="report && (failures.length || moved.length)" class="report" role="status">
      <ul>
        <li v-for="r in failures" :key="r.id" class="bad">« {{ r.name || "élément inconnu" }} » : {{ r.error }}</li>
        <li v-for="r in moved" :key="r.id">
          « {{ r.name }} »
          <template v-if="r.renamed"> : le nom était pris, revenu sous « {{ r.target?.split(/[\\/]/).pop() }} »</template>
          <template v-if="r.recreated">{{ r.renamed ? " ;" : " :" }} dossier d'origine recréé</template>
          <button v-if="r.target" class="link" @click="emit('reveal', r.target)">Afficher</button>
        </li>
      </ul>
      <button class="link" @click="report = null">Fermer</button>
    </div>
    <div v-else-if="lastTarget" class="report" role="status">
      <span>Restauré : {{ lastTarget }}</span>
      <button class="link" @click="emit('reveal', lastTarget)">Afficher</button>
    </div>

    <div class="list" role="grid" :aria-rowcount="items.length" aria-label="Éléments de la Corbeille">
      <div class="head" role="row">
        <button
          v-for="c in columns"
          :key="c.key"
          :class="[c.cls, { on: sort === c.key }]"
          role="columnheader"
          :aria-sort="sort === c.key ? (descending ? 'descending' : 'ascending') : 'none'"
          @click="setSort(c.key)"
        >
          <span>{{ c.label }}</span>
          <svg v-if="sort === c.key" class="arrow" :class="{ down: descending }" viewBox="0 0 10 10" aria-hidden="true">
            <path d="M2 6.5 5 3.5l3 3" />
          </svg>
        </button>
      </div>
      <div ref="body" class="body" @scroll="scrollTop = ($event.target as HTMLElement).scrollTop">
        <div class="sheet" :style="{ height: `${items.length * ROW}px` }">
          <div
            v-for="{ item, index } in visible"
            :key="item.id"
            class="row"
            role="row"
            :class="{ sel: selected.has(item.id), cur: index === cursor }"
            :style="{ transform: `translateY(${index * ROW}px)` }"
            :aria-selected="selected.has(item.id)"
            :title="`${item.original}\nsupprimé le ${fullDate(item.deleted)}`"
            @mousedown.left="pick(index, $event.shiftKey ? 'range' : $event.ctrlKey ? 'toggle' : 'single')"
            @dblclick="restore"
          >
            <span class="c-name">
              <img v-if="icons.get(item.icon)?.image" class="ico" :src="icons.get(item.icon)!.image!" alt="" />
              <svg v-else-if="item.dir" class="ico folder" viewBox="0 0 20 20" aria-hidden="true">
                <path d="M2.5 5.5a1.5 1.5 0 0 1 1.5-1.5h3.6l1.6 1.8h6.8a1.5 1.5 0 0 1 1.5 1.5v7.2a1.5 1.5 0 0 1-1.5 1.5H4a1.5 1.5 0 0 1-1.5-1.5z" />
              </svg>
              <span v-else class="ico ext" :data-family="family(item.ext)">{{ item.ext.slice(0, 4) || "·" }}</span>
              <span class="label">{{ item.name }}</span>
            </span>
            <span class="c-folder">{{ item.folder }}</span>
            <span class="c-date">{{ date(item.deleted) }}</span>
            <span class="c-size">{{ size(item.size) }}</span>
          </div>
        </div>
        <div v-if="view && items.length === 0" class="empty">
          <p class="empty-title">La Corbeille est vide.</p>
          <p class="empty-hint">Ce que tu envoies à la Corbeille (<kbd>Suppr</kbd>) arrive ici, et peut toujours revenir.</p>
        </div>
        <div v-if="view?.problems.length" class="problems">
          {{ plural(view.problems.length, "élément illisible") }} (ignoré{{ view.problems.length > 1 ? "s" : "" }}) :
          {{ view.problems.slice(0, 3).join(" ; ") }}
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
/* Le cadre du panneau des dossiers (`.panel` de ExplorerApp.vue). */
.bin-view {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  margin: 0 16px 10px;
  border-radius: var(--r-panel);
  border: 1px solid var(--rule);
  background: var(--surface);
  overflow: hidden;
  outline: none;
}

/* La barre, comme celle de l'accueil. */
.bar {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  min-height: 48px;
  padding: 6px 12px 0 8px;
}

h2 {
  margin: 0;
  font: 600 15px / 1.3 var(--din);
}

.hint {
  color: var(--text-2);
  font: var(--t-small) / 1.3 var(--din);
}

.spacer {
  flex: 1;
}

.link {
  border: 0;
  background: transparent;
  color: var(--accent);
  cursor: pointer;
  padding: 4px 6px;
}

.back {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.back svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
  stroke-linecap: round;
}

.primary:disabled {
  opacity: 0.45;
  cursor: default;
  filter: none;
}

.pulse {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--accent);
  opacity: 0.6;
}

.rule-note {
  margin: 2px 18px 8px;
  font-size: var(--t-small);
  color: var(--text-2);
}

.report {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  margin: 0 12px 8px;
  padding: 8px 12px;
  border-radius: var(--r-field);
  background: var(--chip);
  font-size: var(--t-small);
}

.report ul {
  flex: 1;
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.report span {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  padding-top: 4px;
}

.report .bad {
  color: var(--danger);
}

/* --- La liste : celle de FileList.vue, colonnes de la Corbeille. */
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
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) 128px 84px;
  align-items: center;
}

.head {
  height: 30px;
  margin: 0 8px;
  border-bottom: 1px solid var(--rule);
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

.row.cur {
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--subject) 60%, transparent);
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

.c-folder {
  font-size: var(--t-small);
  color: var(--text-2);
}

.c-date,
.c-size {
  font: var(--t-small) / 1 var(--din);
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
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

.problems {
  position: sticky;
  bottom: 0;
  margin-top: 8px;
  font-size: var(--t-small);
  color: var(--text-2);
}

@container (max-width: 640px) {
  .head,
  .row {
    grid-template-columns: minmax(0, 1fr) 118px 78px;
  }

  .head .c-folder,
  .row .c-folder {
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
