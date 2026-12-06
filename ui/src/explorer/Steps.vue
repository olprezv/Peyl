<script setup lang="ts">
// L'escalier d'intercalaires (jalon 14, choisi sur maquettes) : le chemin du
// dossier affiché, une seule fois, à gauche. Chaque niveau est une marche un
// peu plus en retrait, dessinée comme un intercalaire de classeur, avec la
// couleur du dossier de cours sur son bord. La première marche, « Ce PC »,
// ramène à l'accueil, aux dossiers principaux et aux lecteurs.
//
// Un clic sur le nom d'une marche y va ; un clic sur son chevron ouvre ses
// dossiers voisins, pour sauter de côté (TD → TP) sans remonter. Au-delà de
// 7 niveaux, les marches du milieu se replient en une seule.
//
// Jalon 25 (maquette A) : les favoris en tête de la colonne, au-dessus de
// l'escalier, dans tous les dossiers. On les range en les glissant dans la
// liste ; on y dépose aussi des fichiers, comme sur une marche.
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { explorer, type Crumb, type HomeItemView, type PlaceView } from "../api";
import * as dnd from "./dnd";
import { size } from "./format";

export interface FavoriteRow {
  path: string;
  name: string;
  exists: boolean;
  /** La couleur du dossier de cours qui le contient, sinon `null`. */
  color: string | null;
  /** Le dossier affiché. */
  current: boolean;
}

const props = defineProps<{
  crumbs: Crumb[];
  /** Rang de la marche du dossier de cours (couleur à partir d'elle), -1 sinon. */
  subjectFrom: number;
  places: HomeItemView[];
  drives: PlaceView[];
  showHidden: boolean;
  favorites: FavoriteRow[];
}>();

const emit = defineEmits<{
  go: [path: string];
  home: [];
  drop: [dest: string, e: DragEvent];
  openTab: [path: string];
  /** Jalon 25 : ranger (glisser dans la liste) et retirer un favori. */
  reorder: [from: number, to: number];
  unfavorite: [path: string];
}>();

// --- Favoris : ranger en glissant (un type à part des fichiers glissés)
const FAV_MIME = "application/x-indexfiles-favori";
const favDragging = ref(-1);
/** La place où le favori glissé irait (ligne au-dessus de cette rangée). */
const favInsert = ref(-1);

function onFavStart(e: DragEvent, index: number) {
  if (!e.dataTransfer) return;
  favDragging.value = index;
  e.dataTransfer.setData(FAV_MIME, String(index));
  e.dataTransfer.effectAllowed = "move";
}

function onFavEnd() {
  favDragging.value = -1;
  favInsert.value = -1;
}

function onFavOver(e: DragEvent, index: number, path: string) {
  if (favDragging.value >= 0 && e.dataTransfer?.types.includes(FAV_MIME)) {
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    const row = (e.currentTarget as HTMLElement).getBoundingClientRect();
    favInsert.value = e.clientY > row.top + row.height / 2 ? index + 1 : index;
    return;
  }
  onOver(e, path);
}

function onFavDrop(e: DragEvent, path: string) {
  if (favDragging.value >= 0 && e.dataTransfer?.types.includes(FAV_MIME)) {
    e.preventDefault();
    const from = favDragging.value;
    // La place compte sans le favori retiré de sa place d'origine.
    const to = favInsert.value > from ? favInsert.value - 1 : favInsert.value;
    onFavEnd();
    if (to >= 0 && to !== from) emit("reorder", from, to);
    return;
  }
  onDrop(e, path);
}

const FOLD_AFTER = 7;
const KEEP_END = 5;

const unfolded = ref(false);
watch(
  () => props.crumbs.at(-1)?.path,
  () => {
    unfolded.value = false;
    void loadNeighbours();
  },
);

interface Step {
  kind: "crumb" | "fold";
  index: number;
  name: string;
  path: string;
  hidden?: number;
}

const steps = computed<Step[]>(() => {
  const all = props.crumbs.map((c, index) => ({ kind: "crumb" as const, index, name: c.name, path: c.path }));
  if (unfolded.value || all.length <= FOLD_AFTER) return all;
  const hidden = all.length - 1 - KEEP_END;
  return [all[0], { kind: "fold" as const, index: -1, name: "", path: "", hidden }, ...all.slice(-KEEP_END)];
});

const last = computed(() => props.crumbs.length - 1);

/** Retrait d'une marche : une marche de plus par niveau affiché. */
const indent = (position: number) => `${Math.min(position, 8) * 10}px`;

// --- Voisins (menu d'une marche)
interface Flyout {
  /** -1 : « Ce PC ». */
  index: number;
  title: string;
  items: Array<{ name: string; path: string; note?: string; current: boolean; home?: boolean }>;
  top: number;
  left: number;
  loading: boolean;
}

const flyout = ref<Flyout | null>(null);
const flyoutEl = ref<HTMLElement | null>(null);

async function openFlyout(index: number, e: MouseEvent) {
  const button = (e.currentTarget as HTMLElement).closest(".step") as HTMLElement;
  const rect = button.getBoundingClientRect();
  if (flyout.value?.index === index) {
    flyout.value = null;
    return;
  }
  const at = { top: rect.top, left: rect.right + 6, loading: true };
  const here = props.crumbs[index]?.path.toLowerCase();
  if (index === -1) {
    flyout.value = {
      index,
      title: "Accès direct",
      items: [
        { name: "Accueil", path: "", current: false, home: true },
        ...props.places.filter((p) => p.exists).map((p) => ({ name: p.name, path: p.path, current: false })),
        ...props.drives.map((d) => ({
          name: d.name,
          path: d.path,
          note: d.free != null ? `${size(d.free)} libres` : undefined,
          current: d.path.toLowerCase() === props.crumbs[0]?.path.toLowerCase(),
        })),
      ],
      ...at,
      loading: false,
    };
  } else if (index === 0) {
    flyout.value = {
      index,
      title: "Lecteurs",
      items: props.drives.map((d) => ({
        name: d.name,
        path: d.path,
        note: d.free != null ? `${size(d.free)} libres` : undefined,
        current: d.path.toLowerCase() === here,
      })),
      ...at,
      loading: false,
    };
  } else {
    const parent = props.crumbs[index - 1];
    flyout.value = { index, title: `Dans ${parent.name}`, items: [], ...at };
    try {
      const dirs = await explorer.subdirs(parent.path, props.showHidden);
      if (flyout.value?.index !== index) return;
      flyout.value.items = dirs.map((d) => ({ name: d.name, path: d.path, current: d.path.toLowerCase() === here }));
    } catch {
      if (flyout.value?.index === index) flyout.value.items = [];
    }
    if (flyout.value) flyout.value.loading = false;
  }
  await nextTick();
  placeFlyout();
}

/** Garde le menu dans la fenêtre (une marche tout en bas). */
function placeFlyout() {
  const f = flyout.value;
  const el = flyoutEl.value;
  if (!f || !el) return;
  const h = el.offsetHeight;
  f.top = Math.max(8, Math.min(f.top, window.innerHeight - h - 8));
  f.left = Math.min(f.left, window.innerWidth - el.offsetWidth - 8);
}

function pickFlyout(item: Flyout["items"][number]) {
  flyout.value = null;
  if (item.home) emit("home");
  else emit("go", item.path);
}

function onDocDown(e: MouseEvent) {
  if (!flyout.value) return;
  const t = e.target as HTMLElement;
  if (!t.closest(".flyout") && !t.closest(".chevron")) flyout.value = null;
}

function onDocKey(e: KeyboardEvent) {
  if (flyout.value && e.key === "Escape") {
    e.stopPropagation();
    flyout.value = null;
  }
}

onMounted(() => {
  window.addEventListener("mousedown", onDocDown);
  window.addEventListener("keydown", onDocKey, true);
  void loadNeighbours();
});
onUnmounted(() => {
  window.removeEventListener("mousedown", onDocDown);
  window.removeEventListener("keydown", onDocKey, true);
});

// --- Sous l'escalier : les autres dossiers du dossier parent
const neighbours = ref<Crumb[]>([]);
const parentName = computed(() => props.crumbs.at(-2)?.name ?? "");

async function loadNeighbours() {
  const parent = props.crumbs.at(-2);
  const here = props.crumbs.at(-1)?.path.toLowerCase();
  if (!parent) {
    neighbours.value = [];
    return;
  }
  try {
    const dirs = await explorer.subdirs(parent.path, props.showHidden);
    if (props.crumbs.at(-2)?.path !== parent.path) return;
    neighbours.value = dirs.filter((d) => d.path.toLowerCase() !== here).slice(0, 60);
  } catch {
    neighbours.value = [];
  }
}

// --- Glisser-déposer sur une marche
const target = ref<string | null>(null);

function onOver(e: DragEvent, path: string) {
  if (dnd.over(e, path)) target.value = path;
}

function onDrop(e: DragEvent, path: string) {
  target.value = null;
  if (!dnd.ours(e)) return;
  e.preventDefault();
  emit("drop", path, e);
}

function onAux(e: MouseEvent, path: string) {
  if (e.button === 1) {
    e.preventDefault();
    emit("openTab", path);
  }
}
</script>

<template>
  <nav class="steps" aria-label="Chemin">
    <section class="favs" aria-labelledby="favs-title">
      <p id="favs-title" class="aside favs-title">
        <svg class="star" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 1.8l1.9 3.9 4.3.6-3.1 3 .7 4.3L8 11.6l-3.8 2 .7-4.3-3.1-3 4.3-.6z" /></svg>
        Favoris
      </p>
      <p v-if="!favorites.length" class="favs-empty">L'étoile à côté du titre ajoute le dossier affiché.</p>
      <ul v-else class="fav-list" @dragleave="favInsert = -1">
        <li
          v-for="(f, i) in favorites"
          :key="f.path"
          :class="{
            before: favInsert === i && favDragging >= 0,
            after: favInsert === i + 1 && i === favorites.length - 1 && favDragging >= 0,
          }"
          draggable="true"
          @dragstart="onFavStart($event, i)"
          @dragend="onFavEnd"
          @dragover="onFavOver($event, i, f.path)"
          @drop="onFavDrop($event, f.path)"
        >
          <button
            class="fav"
            :class="{ current: f.current, missing: !f.exists, target: target === f.path, lifted: favDragging === i }"
            :title="f.exists ? f.path : `Introuvable : ${f.path}`"
            :aria-current="f.current ? 'page' : undefined"
            @click="emit('go', f.path)"
            @auxclick="onAux($event, f.path)"
            @mousedown.middle.prevent
            @dragleave="target = null"
          >
            <span class="fav-dot" :style="f.color ? { background: f.color } : undefined" aria-hidden="true"></span>
            <span class="label">{{ f.name }}</span>
            <kbd v-if="i < 9" class="fav-key">Ctrl {{ i + 1 }}</kbd>
          </button>
          <button class="fav-remove" :aria-label="`Retirer ${f.name} des favoris`" title="Retirer des favoris" @click="emit('unfavorite', f.path)">
            <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3 3 9" /></svg>
          </button>
        </li>
      </ul>
    </section>

    <div class="step root" :class="{ open: flyout?.index === -1 }">
      <button class="go" title="Accueil" @click="emit('home')">
        <svg class="pc" viewBox="0 0 20 20" aria-hidden="true">
          <rect x="2.5" y="3.5" width="15" height="10" rx="1.5" />
          <path d="M7 17h6M10 13.5V17" />
        </svg>
        <span class="label">Ce PC</span>
      </button>
      <button class="chevron" aria-label="Accès direct : dossiers principaux et lecteurs" :aria-expanded="flyout?.index === -1" @click="openFlyout(-1, $event)">
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 2.5 8 6l-3.5 3.5" /></svg>
      </button>
    </div>

    <template v-for="(s, position) in steps" :key="s.kind === 'fold' ? 'fold' : s.path">
      <button v-if="s.kind === 'fold'" class="step fold" :style="{ marginLeft: indent(position + 1) }" @click="unfolded = true">
        <span class="label">… {{ s.hidden }} niveaux</span>
      </button>
      <div
        v-else
        class="step"
        :class="{
          current: s.index === last,
          colored: subjectFrom >= 0 && s.index >= subjectFrom,
          open: flyout?.index === s.index,
          target: target === s.path,
        }"
        :style="{ marginLeft: indent(position + 1) }"
        :title="s.path"
        @dragover="onOver($event, s.path)"
        @dragleave="target = null"
        @drop="onDrop($event, s.path)"
        @auxclick="onAux($event, s.path)"
        @mousedown.middle.prevent
      >
        <button class="go" @click="emit('go', s.path)">
          <span class="label">{{ s.name }}</span>
        </button>
        <button
          class="chevron"
          :aria-label="`Dossiers voisins de ${s.name}`"
          :aria-expanded="flyout?.index === s.index"
          @click="openFlyout(s.index, $event)"
        >
          <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 2.5 8 6l-3.5 3.5" /></svg>
        </button>
      </div>
    </template>

    <template v-if="neighbours.length">
      <p class="aside">Aussi dans {{ parentName }}</p>
      <ul class="neighbours">
        <li v-for="n in neighbours" :key="n.path">
          <button
            :title="n.path"
            :class="{ target: target === n.path }"
            @click="emit('go', n.path)"
            @auxclick="onAux($event, n.path)"
            @mousedown.middle.prevent
            @dragover="onOver($event, n.path)"
            @dragleave="target = null"
            @drop="onDrop($event, n.path)"
          >
            <span class="mini-folder" aria-hidden="true"></span>
            <span class="label">{{ n.name }}</span>
          </button>
        </li>
      </ul>
    </template>

    <div
      v-if="flyout"
      ref="flyoutEl"
      class="flyout"
      role="menu"
      :aria-label="flyout.title"
      :style="{ top: `${flyout.top}px`, left: `${flyout.left}px` }"
    >
      <p class="flyout-title">{{ flyout.title }}</p>
      <p v-if="flyout.loading" class="flyout-note">Lecture…</p>
      <p v-else-if="!flyout.items.length" class="flyout-note">Aucun dossier.</p>
      <div class="flyout-list">
        <button
          v-for="item in flyout.items"
          :key="item.path || 'home'"
          role="menuitem"
          :class="{ current: item.current }"
          :title="item.path || 'Accueil'"
          @click="pickFlyout(item)"
        >
          <span class="mini-folder" :class="{ home: item.home }" aria-hidden="true"></span>
          <span class="label">{{ item.name }}</span>
          <span v-if="item.note" class="note">{{ item.note }}</span>
        </button>
      </div>
    </div>
  </nav>
</template>

<style scoped>
.steps {
  width: 270px;
  flex: none;
  display: flex;
  flex-direction: column;
  padding: 14px 0 14px 10px;
  border-right: 1px solid var(--rule);
  overflow-y: auto;
  overflow-x: hidden;
}

/* Une marche : un intercalaire, arrondi à gauche, ouvert à droite. */
.step {
  position: relative;
  flex: none;
  display: flex;
  align-items: stretch;
  height: 34px;
  margin-bottom: 3px;
  border: 1px solid transparent;
  border-right: 0;
  border-radius: 10px 0 0 10px;
  background: color-mix(in srgb, var(--text) 4%, transparent);
  box-shadow: inset 4px 0 0 var(--rule-strong);
}

.step.colored {
  background: color-mix(in srgb, var(--subject) 9%, transparent);
  box-shadow: inset 4px 0 0 var(--subject);
}

.step:hover,
.step.open {
  background: var(--hover);
}

.step.colored:hover,
.step.colored.open {
  background: color-mix(in srgb, var(--subject) 16%, transparent);
}

/* Le dossier affiché : le plus grand intercalaire, raccordé à la grille. */
.step.current {
  height: 44px;
  margin-right: -1px;
  background: var(--deep);
  border-color: var(--rule);
  z-index: 1;
  font-weight: 600;
  font-size: 14px;
}

.step.current:hover {
  background: var(--deep);
}

.step.target {
  box-shadow:
    inset 4px 0 0 var(--subject),
    inset 0 0 0 2px var(--subject);
}

.step.root {
  box-shadow: inset 4px 0 0 var(--neutral);
}

.step.fold {
  align-items: center;
  padding: 0 12px 0 16px;
  border: 1px dashed var(--rule-strong);
  border-right: 0;
  background: transparent;
  color: var(--text-2);
  cursor: pointer;
}

.go,
.chevron {
  border: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  cursor: pointer;
}

.go {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 0 4px 0 14px;
  text-align: left;
}

.label {
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.chevron {
  flex: none;
  width: 30px;
  display: grid;
  place-items: center;
  color: var(--text-2);
  border-radius: 6px;
}

.chevron:hover {
  color: var(--text);
}

.chevron svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
  transition: transform 0.12s;
}

.open .chevron svg {
  transform: rotate(90deg);
}

.pc {
  width: 16px;
  height: 16px;
  flex: none;
  fill: none;
  stroke: var(--neutral);
  stroke-width: 1.6;
  stroke-linecap: round;
}

.aside {
  margin: 16px 10px 6px 18px;
  font: var(--t-xs) / 1.3 var(--din);
  color: var(--text-2);
}

.neighbours {
  list-style: none;
  margin: 0 10px 0 14px;
  padding: 0 0 0 6px;
  border-left: 1px solid var(--rule);
}

.neighbours button {
  width: 100%;
  height: 28px;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 8px;
  border: 0;
  border-radius: var(--r-row);
  background: transparent;
  color: var(--text-2);
  text-align: left;
  cursor: pointer;
}

.neighbours button:hover {
  background: var(--hover);
  color: var(--text);
}

.neighbours button.target {
  box-shadow: inset 0 0 0 2px var(--subject);
}

/* --- Favoris (jalon 25) : au-dessus de l'escalier, séparés par un filet. */
.favs {
  flex: none;
  margin: 0 10px 14px 0;
  padding-bottom: 12px;
  border-bottom: 1px solid var(--rule);
}

.favs-title {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 0 0 6px 8px;
}

.star {
  width: 12px;
  height: 12px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.4;
  stroke-linejoin: round;
}

.favs-empty {
  margin: 0 8px;
  font-size: var(--t-small);
  line-height: 1.4;
  color: var(--text-2);
}

.fav-list {
  list-style: none;
  margin: 0;
  padding: 0;
}

.fav-list li {
  position: relative;
  display: flex;
  align-items: center;
}

/* Où le favori glissé irait. */
.fav-list li.before::before,
.fav-list li.after::after {
  content: "";
  position: absolute;
  left: 6px;
  right: 6px;
  height: 2px;
  border-radius: 1px;
  background: var(--accent);
}

.fav-list li.before::before {
  top: -1px;
}

.fav-list li.after::after {
  bottom: -1px;
}

.fav {
  flex: 1;
  min-width: 0;
  height: 30px;
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 0 34px 0 8px;
  border: 0;
  border-radius: var(--r-row);
  background: transparent;
  color: var(--text);
  font: inherit;
  text-align: left;
  cursor: pointer;
}

.fav:hover {
  background: var(--hover);
}

.fav.current {
  background: var(--sel);
  font-weight: 600;
}

.fav.missing {
  color: var(--text-2);
}

.fav.missing .label {
  text-decoration: line-through;
  text-decoration-color: var(--rule-strong);
}

.fav.target {
  box-shadow: inset 0 0 0 2px var(--subject);
}

.fav.lifted {
  opacity: 0.45;
}

.fav-dot {
  flex: none;
  width: 10px;
  height: 10px;
  border-radius: 3px;
  background: var(--neutral);
}

.fav-key {
  margin-left: auto;
  flex: none;
  font: var(--t-xs) / 1 var(--din);
  color: var(--text-2);
}

/* La croix prend la place du raccourci au survol de la rangée. */
.fav-remove {
  position: absolute;
  right: 4px;
  width: 24px;
  height: 24px;
  display: grid;
  place-items: center;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text-2);
  cursor: pointer;
  opacity: 0;
}

.fav-list li:hover .fav-remove,
.fav-remove:focus-visible {
  opacity: 1;
}

.fav-list li:hover .fav-key {
  visibility: hidden;
}

.fav-remove:hover {
  background: var(--hover);
  color: var(--text);
}

.fav-remove svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
}

.mini-folder {
  flex: none;
  width: 14px;
  height: 10px;
  border-radius: 2px 3px 3px 3px;
  background: var(--folder);
}

.mini-folder.home {
  background: var(--neutral);
  border-radius: 3px;
}

.flyout {
  position: fixed;
  z-index: 30;
  width: 250px;
  max-height: min(420px, calc(100vh - 16px));
  display: flex;
  flex-direction: column;
  padding: 6px;
  border-radius: var(--r-float);
  background: var(--raise);
  border: 1px solid var(--rule);
  box-shadow: var(--shadow-menu);
}

.flyout-title {
  margin: 4px 8px 6px;
  font: var(--t-xs) / 1.3 var(--din);
  color: var(--text-2);
}

.flyout-note {
  margin: 4px 8px 8px;
  color: var(--text-2);
}

.flyout-list {
  overflow-y: auto;
}

.flyout-list button {
  width: 100%;
  height: 32px;
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 0 10px;
  border: 0;
  border-radius: 8px;
  background: transparent;
  text-align: left;
  cursor: pointer;
}

.flyout-list button:hover {
  background: var(--hover);
}

.flyout-list button.current {
  background: var(--sel);
  font-weight: 600;
}

.note {
  margin-left: auto;
  flex: none;
  font: var(--t-xs) / 1 var(--din);
  color: var(--text-2);
}

@media (max-width: 760px) {
  .steps {
    width: 200px;
  }
}
</style>
