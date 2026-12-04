<script setup lang="ts">
// L'accueil (jalon 14) : l'accès direct (dossiers principaux, lecteurs), puis
// les dossiers de cours en cartes, et les fichiers modifiés récemment.
// Tout est éditable (« Modifier l'accueil ») : ajouter, retirer, déplacer,
// renommer l'étiquette, choisir la couleur. Retirer un dossier de l'accueil
// ne touche jamais au disque ; renommer l'étiquette ne renomme pas le dossier.
// Jalon 22 : la carte « Téléchargements » (derniers arrivés, en cours,
// nettoyage, copies), masquable comme le reste.
import { computed, onUnmounted, reactive, ref, watch } from "vue";
import { api, downloadsDuplicates, downloadsProgress, explorer, family, home, homeConfig, type CardView, type DownloadProgress, type Duplicates, type EntryView, type HomeItemView, type HomeView, type RecentView } from "../api";
import * as dnd from "./dnd";
import { lastVisit } from "./folderPrefs";
import { date, size } from "./format";
import { arrival, arrivalLabel, downloadsSummary, OLD_INSTALLER_DAYS, pathKey, progressLabel, progressRatio, type DownloadsSummary } from "./groups";
import { icons, want as wantIcons } from "./icons";
import { thumbOf, want as wantThumbs } from "./thumbs";

const props = defineProps<{ view: HomeView | null; thumbnails: boolean }>();
const emit = defineEmits<{
  go: [path: string];
  reveal: [path: string];
  openTab: [path: string];
  drop: [dest: string, e: DragEvent];
  changed: [view: HomeView];
  say: [text: string, error: boolean];
  /** Jalon 18 : montrer la Corbeille dans IndexFiles (celle de Windows s'ouvre de là). */
  bin: [];
  /** Jalon 22 : ouvrir `dir` avec ces éléments sélectionnés ; `recycle` : puis
   * proposer de les mettre à la Corbeille (toujours après confirmation). */
  select: [dir: string, paths: string[], recycle: boolean];
}>();

// --- Jalon 22 : la carte Téléchargements
const dl = ref<DownloadsSummary | null>(null);
const dlNow = ref(Date.now());
let dlTimer = 0;
let dlSeq = 0;

async function readDownloads() {
  window.clearTimeout(dlTimer);
  const dir = props.view?.downloads;
  if (!dir || !props.view?.showDownloads) {
    dl.value = null;
    return;
  }
  const mine = ++dlSeq;
  try {
    // Le fichier de Norl est minuscule : lu à chaque tour. Le dossier n'est
    // relu que pendant un téléchargement, quand la liste de Norl change, ou
    // toutes les 30 s (`.crdownload` des autres navigateurs).
    const items = await downloadsProgress().catch(() => [] as DownloadProgress[]);
    if (mine !== dlSeq) return;
    const t = Date.now();
    const sig = items.map((i) => `${i.path}|${i.state}`).sort().join("\n");
    const busy = !!dl.value?.partial.length || items.length > 0;
    if (!dlListing || dlListingDir !== dir || busy || sig !== dlSig || t - dlListedAt > 30_000) {
      dlListing = (await explorer.peek(dir, { showHidden: false, sort: "modified", descending: true })).entries;
      if (mine !== dlSeq) return;
      dlListingDir = dir;
      dlListedAt = t;
      readDuplicates(dir);
    } else if (dupes.value?.partial && !dupesBusy) readDuplicates(dir);
    dlSig = sig;
    const listing = { entries: dlListing };
    dlNow.value = t;
    // Norl : sa progression ; autres navigateurs : un fichier qui a grossi
    // depuis la lecture précédente (taille totale inconnue).
    const live = new Map<string, DownloadProgress>();
    for (const e of listing.entries) {
      if (e.dir) continue;
      const k = pathKey(e.path);
      const before = dlSizes.get(k);
      if (before !== undefined && e.size > before) dlGrowth.set(k, t);
      const at = dlGrowth.get(k);
      if (at !== undefined && t - at < 8_000) {
        live.set(k, { path: e.path, filename: e.name, received: e.size, total: 0, speed: 0, state: "progressing", startTime: 0, awaiting: false });
      }
    }
    dlSizes = new Map(listing.entries.filter((e) => !e.dir).map((e) => [pathKey(e.path), e.size]));
    for (const i of items) if (!i.awaiting) live.set(pathKey(i.path), i);
    dlProgress.value = live;
    dlAwaiting.value = items.filter((i) => i.awaiting);
    dl.value = downloadsSummary(listing.entries, lastVisit(dir), t, 5, live);
    wantIcons([...dl.value.partial, ...dl.value.recent.map((r) => r.entry)].map((e) => e.icon));
  } catch {
    if (mine === dlSeq) {
      dl.value = null;
      dlListing = null;
    }
  }
  // Chaque seconde pendant un téléchargement, toutes les 5 s sinon (le dossier,
  // lui, au plus toutes les 30 s), 10 s fenêtre cachée.
  const busy = !!dl.value?.partial.length || dlAwaiting.value.length > 0;
  if (mine === dlSeq) dlTimer = window.setTimeout(readDownloads, document.hidden ? 10_000 : busy ? 1_000 : 5_000);
}
const dlProgress = ref(new Map<string, DownloadProgress>());
const dlAwaiting = ref<DownloadProgress[]>([]);
let dlSizes = new Map<string, number>();
let dlListing: EntryView[] | null = null;
let dlListingDir = "";
let dlListedAt = 0;
let dlSig = "";
const dlGrowth = new Map<string, number>();
watch(() => [props.view?.downloads, props.view?.showDownloads] as const, readDownloads, { immediate: true });
onUnmounted(() => {
  window.clearTimeout(dlTimer);
  ++dlSeq;
});

const total = (list: { size: number }[]) => size(list.reduce((n, e) => n + e.size, 0));

// --- Jalon 23 : fichiers au contenu identique (lus et comparés par le Rust,
// en priorité basse ; un fichier inchangé n'est jamais relu).
const dupes = ref<Duplicates | null>(null);
let dupesBusy = false;

async function readDuplicates(dir: string) {
  if (dupesBusy) return;
  dupesBusy = true;
  try {
    const found = await downloadsDuplicates(dir);
    if (props.view?.downloads === dir) dupes.value = found;
  } catch {
    dupes.value = null;
  } finally {
    dupesBusy = false;
  }
}

/** Les copies en trop (on garde un exemplaire de chaque groupe). */
const extra = computed(() => {
  const groups = dupes.value?.groups ?? [];
  return {
    paths: groups.flatMap((g) => g.copies),
    bytes: groups.reduce((n, g) => n + g.size * g.copies.length, 0),
    groups: groups.length,
  };
});

/** Les copies « (1) » qui ne sont pas des doublons sûrs (contenu différent,
 * ou pas encore comparé). */
const nameCopies = computed(() => {
  const sure = new Set([...extra.value.paths, ...(dupes.value?.groups ?? []).map((g) => g.keep)].map(pathKey));
  return (dl.value?.copies ?? []).filter((e) => !sure.has(pathKey(e.path)));
});

function toggleDownloads() {
  const next = copy();
  if (!next) return;
  next.showDownloads = !next.showDownloads;
  void save(next);
}

function pick(paths: string[], recycle: boolean) {
  const dir = props.view?.downloads;
  if (dir && paths.length) emit("select", dir, paths, recycle);
}

const THUMB = 96;
const ICON = 64;

// --- Cartes des dossiers de cours
const cards = reactive(new Map<string, CardView>());

watch(
  () => props.view?.courses.map((c) => c.path).join("\n"),
  async () => {
    const courses = props.view?.courses ?? [];
    for (const c of courses) {
      if (cards.has(c.path) || !c.exists) continue;
      try {
        cards.set(c.path, await home.card(c.path, 4));
      } catch {
        // Carte sans détails.
      }
    }
  },
  { immediate: true },
);

watch(
  () => [props.view, props.thumbnails, cards.size] as const,
  () => {
    if (!props.view) return;
    wantThumbs(props.view.places.filter((p) => p.exists).map((p) => ({ path: p.path })), ICON, "home-places");
    if (props.thumbnails) wantThumbs([...cards.values()].flatMap((c) => c.recent.map((r) => ({ path: r.path, stamp: r.modified }))), THUMB, "home-recent");
  },
  { immediate: true },
);

const recent = computed(() => {
  const all: Array<RecentView & { color: string; course: string }> = [];
  for (const c of props.view?.courses ?? []) {
    for (const r of cards.get(c.path)?.recent ?? []) all.push({ ...r, color: c.color, course: c.name });
  }
  return all.sort((a, b) => b.modified - a.modified).slice(0, 8);
});

function count(card: CardView | undefined): string {
  if (!card) return "";
  if (card.error) return "illisible";
  const n = card.files.toLocaleString("fr-FR");
  return `${card.truncated ? "plus de " : ""}${n} fichier${card.files > 1 ? "s" : ""}`;
}

// --- Édition
const editing = ref(false);
const confirmReset = ref(false);
const palette = ref<string | null>(null);

async function save(next: HomeView) {
  try {
    const saved = await home.save(homeConfig(next));
    emit("changed", saved);
  } catch (e) {
    emit("say", `accueil non enregistré : ${String(e)}`, true);
  }
}

function copy(): HomeView | null {
  return props.view ? (JSON.parse(JSON.stringify(props.view)) as HomeView) : null;
}

function remove(section: "places" | "courses", i: number) {
  const next = copy();
  if (!next) return;
  next[section].splice(i, 1);
  void save(next);
}

function shift(section: "places" | "courses", i: number, delta: number) {
  const next = copy();
  if (!next) return;
  const j = i + delta;
  if (j < 0 || j >= next[section].length) return;
  [next[section][i], next[section][j]] = [next[section][j], next[section][i]];
  void save(next);
}

function relabel(section: "places" | "courses", i: number, value: string) {
  const next = copy();
  if (!next) return;
  const item = next[section][i];
  const label = value.trim();
  const folderName = item.path.split(/[\\/]/).filter(Boolean).pop() ?? item.path;
  const wanted = label && label !== folderName ? label : null;
  if (wanted === item.label) return;
  item.label = wanted;
  void save(next);
}

function recolor(i: number, color: string | null) {
  const next = copy();
  palette.value = null;
  if (!next) return;
  const item = next.courses[i];
  item.customColor = color !== null;
  if (color) item.color = color;
  void save(next);
}

function retitle(value: string) {
  const next = copy();
  if (!next || value.trim() === next.coursesTitle) return;
  next.coursesTitle = value.trim() || "Mes cours";
  void save(next);
}

async function add(section: "places" | "courses") {
  const folder = await api.pickFolder();
  if (!folder) return;
  const next = copy();
  if (!next) return;
  if (next[section].some((i) => i.path.toLowerCase() === folder.toLowerCase())) {
    emit("say", "ce dossier est déjà sur l'accueil", false);
    return;
  }
  next[section].push({ path: folder, name: "", label: null, color: "", customColor: false, exists: true });
  void save(next);
}

async function reset() {
  confirmReset.value = false;
  try {
    emit("changed", await home.reset());
    cards.clear();
  } catch (e) {
    emit("say", String(e), true);
  }
}

function onKeyLabel(e: KeyboardEvent) {
  e.stopPropagation();
  if (e.key === "Enter") (e.target as HTMLInputElement).blur();
}

// --- Dépôt de fichiers sur une carte (copie / déplacement)
const target = ref<string | null>(null);

function onOver(e: DragEvent, item: HomeItemView) {
  if (editing.value || !item.exists) return;
  if (dnd.over(e, item.path)) target.value = item.path;
}

function onDrop(e: DragEvent, item: HomeItemView) {
  target.value = null;
  if (editing.value || !dnd.ours(e)) return;
  e.preventDefault();
  emit("drop", item.path, e);
}

function open(item: HomeItemView, e?: MouseEvent) {
  if (editing.value) return;
  if (!item.exists) return emit("say", `« ${item.path} » est introuvable`, true);
  if (e?.button === 1) emit("openTab", item.path);
  else emit("go", item.path);
}

function used(free: number | null, total: number | null): number | null {
  return total && free != null ? Math.min(1, Math.max(0, 1 - free / total)) : null;
}
</script>

<template>
  <div v-if="view" class="home" :class="{ editing }">
    <div class="bar">
      <span class="spacer"></span>
      <template v-if="editing">
        <button v-if="view.customized && !confirmReset" class="link" @click="confirmReset = true">Rétablir l'accueil d'origine</button>
        <span v-if="confirmReset" class="confirm">
          Tes changements de l'accueil seront perdus (aucun fichier n'est touché).
          <button class="link danger" @click="reset">Rétablir</button>
          <button class="link" @click="confirmReset = false">Annuler</button>
        </span>
        <button class="primary" @click="(editing = false), (confirmReset = false), (palette = null)">Terminer</button>
      </template>
      <button v-else class="secondary" @click="editing = true">Modifier l'accueil</button>
    </div>

    <section class="pc" aria-labelledby="pc-title">
      <h2 id="pc-title">Ce PC</h2>
      <div class="places">
        <div v-for="(p, i) in view.places" :key="p.path" class="place-wrap">
          <component
            :is="editing ? 'div' : 'button'"
            class="place"
            :class="{ missing: !p.exists, target: target === p.path }"
            :title="p.path"
            @click="open(p)"
            @auxclick.prevent="open(p, $event)"
            @dragover="onOver($event, p)"
            @dragleave="target = null"
            @drop="onDrop($event, p)"
          >
            <img v-if="thumbOf(p.path, ICON)?.image" class="place-icon" :src="thumbOf(p.path, ICON)!.image!" alt="" />
            <span v-else class="place-icon fallback" aria-hidden="true"></span>
            <input
              v-if="editing"
              class="label-edit"
              :value="p.name"
              :aria-label="`Étiquette de ${p.path}`"
              @click.stop
              @keydown="onKeyLabel"
              @blur="relabel('places', i, ($event.target as HTMLInputElement).value)"
            />
            <span v-else class="place-name">{{ p.name }}</span>
          </component>
          <div v-if="editing" class="tools">
            <button :disabled="i === 0" aria-label="Déplacer vers la gauche" @click="shift('places', i, -1)">
              <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M7.5 2.5 4 6l3.5 3.5" /></svg>
            </button>
            <button :disabled="i === view.places.length - 1" aria-label="Déplacer vers la droite" @click="shift('places', i, 1)">
              <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 2.5 8 6l-3.5 3.5" /></svg>
            </button>
            <button class="remove" :aria-label="`Retirer ${p.name} de l'accueil`" title="Retirer de l'accueil" @click="remove('places', i)">
              <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3 3 9" /></svg>
            </button>
          </div>
        </div>
        <button v-if="editing" class="add" @click="add('places')">Ajouter un dossier…</button>
      </div>
      <div class="drives">
        <button
          v-for="d in view.drives"
          :key="d.path"
          class="drive"
          :title="d.path"
          @click="emit('go', d.path)"
          @auxclick.prevent="$event.button === 1 && emit('openTab', d.path)"
        >
          <svg class="disk" viewBox="0 0 24 24" aria-hidden="true">
            <rect x="3" y="7" width="18" height="10" rx="2" />
            <path d="M7 13h5" />
            <circle cx="17" cy="13" r="0.8" />
          </svg>
          <span class="drive-body">
            <span class="drive-name">{{ d.name }}</span>
            <span v-if="used(d.free, d.total) != null" class="gauge" :class="{ full: used(d.free, d.total)! > 0.9 }">
              <span :style="{ width: `${used(d.free, d.total)! * 100}%` }"></span>
            </span>
            <span v-if="d.free != null" class="drive-free">{{ size(d.free) }} libres sur {{ size(d.total ?? 0) }}</span>
          </span>
        </button>
        <button class="drive bin" title="Voir la Corbeille et restaurer un élément" @click="emit('bin')">
          <svg class="disk" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M4.5 6.5h15M9.5 6.5V4.5h5v2M6.5 6.5l1 13h9l1-13M10.5 10v6.5M13.5 10v6.5" />
          </svg>
          <span class="drive-body">
            <span class="drive-name">Corbeille</span>
            <span class="drive-free">voir et restaurer</span>
          </span>
        </button>
      </div>
    </section>

    <!-- Jalon 22 : la carte Téléchargements. -->
    <section v-if="view.downloads && (view.showDownloads || editing)" class="dl" :class="{ off: !view.showDownloads }" aria-labelledby="dl-title">
      <div class="dl-head">
        <h2 id="dl-title">Téléchargements</h2>
        <span v-if="view.showDownloads && dl?.fresh" class="dl-new">
          <i class="dot" aria-hidden="true"></i>
          {{ dl.fresh }} nouveau{{ dl.fresh > 1 ? "x" : "" }} depuis ta dernière visite
        </span>
        <span class="spacer"></span>
        <button v-if="editing" class="link" @click="toggleDownloads">
          {{ view.showDownloads ? "Masquer cette carte" : "Montrer cette carte" }}
        </button>
        <button v-else class="link" @click="emit('go', view.downloads)">Ouvrir le dossier →</button>
      </div>
      <div v-if="view.showDownloads && dl" class="dl-body">
        <div class="dl-list">
          <button v-for="p in dl.partial" :key="p.path" class="dl-item" :title="p.path" @click="emit('reveal', p.path)">
            <span class="dl-dot"></span>
            <img v-if="icons.get(p.icon)?.image" class="dl-ico" :src="icons.get(p.icon)!.image!" alt="" />
            <span v-else class="dl-ico ext" :data-family="family(p.ext)">{{ p.ext.slice(0, 4) }}</span>
            <span class="dl-name">{{ p.name }}</span>
            <span v-if="dlProgress.get(pathKey(p.path))" class="dl-when busy" :class="dlProgress.get(pathKey(p.path))!.state">
              <span
                class="dl-bar"
                :class="{ unknown: progressRatio(dlProgress.get(pathKey(p.path))!) === null }"
                :style="{ '--p': `${(progressRatio(dlProgress.get(pathKey(p.path))!) ?? 0) * 100}%` }"
              ></span>
              {{ progressLabel(dlProgress.get(pathKey(p.path))!, size) }}
            </span>
            <span v-else class="dl-when busy"><i class="pulse" aria-hidden="true"></i>{{ size(p.size) }}… en cours</span>
          </button>
          <!-- Norl : fichier dangereux téléchargé à l'écart (il n'arrive ici qu'après « Garder » ; Norl le retire de la liste une fois fini). -->
          <div v-for="a in dlAwaiting" :key="a.path" class="dl-item awaiting" :title="a.path">
            <span class="dl-dot"></span>
            <span class="dl-ico ext">{{ (a.filename.split(".").pop() ?? "").slice(0, 4) }}</span>
            <span class="dl-name">{{ a.filename }}</span>
            <span class="dl-when">
              {{ progressLabel(a, size) }} · à l'écart, à garder dans Norl
            </span>
          </div>
          <button
            v-for="r in dl.recent"
            :key="r.entry.path"
            class="dl-item"
            :title="r.entry.path"
            @click="emit('reveal', r.entry.path)"
          >
            <span class="dl-dot" :class="{ on: r.fresh }" :title="r.fresh ? 'Arrivé depuis ta dernière visite' : undefined"></span>
            <img v-if="icons.get(r.entry.icon)?.image" class="dl-ico" :src="icons.get(r.entry.icon)!.image!" alt="" />
            <span v-else class="dl-ico ext" :data-family="family(r.entry.ext)">{{ r.entry.ext.slice(0, 4) }}</span>
            <span class="dl-name">{{ r.entry.name }}</span>
            <span v-if="r.versions" class="dl-versions">+ {{ r.versions }} version{{ r.versions > 1 ? "s" : "" }}</span>
            <span class="dl-when">{{ arrivalLabel(arrival(r.entry), dlNow) }}</span>
          </button>
          <p v-if="!dl.partial.length && !dl.recent.length" class="empty">Rien de téléchargé pour l'instant.</p>
        </div>
        <div v-if="dl.installers.length || nameCopies.length || extra.paths.length" class="dl-side">
          <div v-if="dl.installers.length" class="dl-tip">
            <b>Nettoyage</b>
            <span>
              {{ dl.installers.length }} installeur{{ dl.installers.length > 1 ? "s" : "" }} de plus de {{ OLD_INSTALLER_DAYS }} jours
              ({{ total(dl.installers) }})
            </span>
            <span class="dl-actions">
              <button class="secondary" @click="pick(dl.installers.map((e) => e.path), false)">Voir</button>
              <button class="secondary" @click="pick(dl.installers.map((e) => e.path), true)">Mettre à la Corbeille…</button>
            </span>
          </div>
          <div v-if="extra.paths.length" class="dl-tip">
            <b>Doublons</b>
            <span>
              {{ extra.paths.length }} fichier{{ extra.paths.length > 1 ? "s" : "" }} identique{{ extra.paths.length > 1 ? "s" : "" }} à un autre, octet par octet
              ({{ size(extra.bytes) }}) ; un exemplaire de chacun est gardé
            </span>
            <span class="dl-actions">
              <button class="secondary" @click="pick(extra.paths, false)">Voir</button>
              <button class="secondary" @click="pick(extra.paths, true)">Mettre à la Corbeille…</button>
            </span>
          </div>
          <div v-if="nameCopies.length" class="dl-tip">
            <b>{{ extra.paths.length ? "Même nom" : "Doublons" }}</b>
            <span>
              {{ nameCopies.length }} copie{{ nameCopies.length > 1 ? "s" : "" }} « (1) », « (2) »… d'un nom téléchargé plus récemment
              ({{ total(nameCopies) }})
            </span>
            <span class="dl-actions">
              <button class="secondary" @click="pick(nameCopies.map((e) => e.path), false)">Voir</button>
            </span>
          </div>
        </div>
      </div>
    </section>

    <div class="lower">
      <section class="courses" aria-labelledby="courses-title">
        <div class="courses-head">
          <input
            v-if="editing"
            id="courses-title"
            class="title-edit"
            :value="view.coursesTitle"
            aria-label="Titre de la section"
            @keydown="onKeyLabel"
            @blur="retitle(($event.target as HTMLInputElement).value)"
          />
          <h2 v-else id="courses-title">{{ view.coursesTitle }}</h2>
          <span class="hint">{{ view.courses.length }} dossier{{ view.courses.length > 1 ? "s" : "" }}</span>
        </div>
        <p v-if="!view.courses.length && !editing" class="empty">
          Aucun dossier ici. « Modifier l'accueil », puis « Ajouter un dossier », ou clic droit sur un dossier :
          « Épingler à l'accueil ».
        </p>
        <div class="cards">
          <div
            v-for="(c, i) in view.courses"
            :key="c.path"
            class="card"
            :class="{ missing: !c.exists, target: target === c.path }"
            :style="{ '--card': c.color }"
            :title="c.path"
            @click="open(c)"
            @auxclick.prevent="open(c, $event)"
            @dragover="onOver($event, c)"
            @dragleave="target = null"
            @drop="onDrop($event, c)"
          >
            <div class="card-head">
              <input
                v-if="editing"
                class="label-edit"
                :value="c.name"
                :aria-label="`Étiquette de ${c.path}`"
                @click.stop
                @keydown="onKeyLabel"
                @blur="relabel('courses', i, ($event.target as HTMLInputElement).value)"
              />
              <button v-else class="card-name" @click.stop="open(c)">{{ c.name }}</button>
              <span class="count">{{ c.exists ? count(cards.get(c.path)) : "introuvable" }}</span>
            </div>
            <div class="strip">
              <template v-for="r in cards.get(c.path)?.recent ?? []" :key="r.path">
                <img v-if="thumbOf(r.path, THUMB, r.modified)?.image" class="mini" :class="{ icon: !thumbOf(r.path, THUMB, r.modified)!.real }" :src="thumbOf(r.path, THUMB, r.modified)!.image!" :alt="r.name" :title="r.name" />
                <span v-else class="mini blank" :title="r.name">{{ r.ext.slice(0, 4) }}</span>
              </template>
            </div>
            <p class="last">
              <template v-if="cards.get(c.path)?.recent[0]">
                {{ date(cards.get(c.path)!.recent[0].modified) }} : {{ cards.get(c.path)!.recent[0].name }}
              </template>
            </p>
            <div v-if="editing" class="tools" @click.stop>
              <button :disabled="i === 0" aria-label="Déplacer avant" @click="shift('courses', i, -1)">
                <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M7.5 2.5 4 6l3.5 3.5" /></svg>
              </button>
              <button :disabled="i === view.courses.length - 1" aria-label="Déplacer après" @click="shift('courses', i, 1)">
                <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 2.5 8 6l-3.5 3.5" /></svg>
              </button>
              <button class="swatch-button" :aria-label="`Couleur de ${c.name}`" :aria-expanded="palette === c.path" @click="palette = palette === c.path ? null : c.path">
                <span class="swatch" :style="{ background: c.color }"></span>
              </button>
              <button class="remove" :aria-label="`Retirer ${c.name} de l'accueil`" title="Retirer de l'accueil" @click="remove('courses', i)">
                <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3 3 9" /></svg>
              </button>
              <div v-if="palette === c.path" class="palette" role="menu" aria-label="Couleurs">
                <button
                  v-for="color in view.palette"
                  :key="color"
                  class="swatch"
                  role="menuitemradio"
                  :aria-checked="c.color === color"
                  :aria-label="color"
                  :style="{ background: color }"
                  @click="recolor(i, color)"
                ></button>
                <button class="link auto" role="menuitemradio" :aria-checked="!c.customColor" @click="recolor(i, null)">Automatique</button>
              </div>
            </div>
          </div>
          <button v-if="editing" class="add card-add" @click="add('courses')">Ajouter un dossier…</button>
        </div>
      </section>

      <aside v-if="recent.length" class="recent" aria-labelledby="recent-title">
        <h2 id="recent-title">Modifiés récemment</h2>
        <button v-for="r in recent" :key="r.path" class="recent-item" :title="r.path" @click="emit('reveal', r.path)">
          <span class="bar-color" :style="{ background: r.color }"></span>
          <span class="recent-body">
            <span class="recent-name">{{ r.name }}</span>
            <span class="recent-where">{{ r.course }}</span>
          </span>
          <span class="recent-when">{{ date(r.modified) }}</span>
        </button>
      </aside>
    </div>
  </div>
</template>

<style scoped>
.home {
  flex: 1;
  min-width: 0;
  overflow-y: auto;
  padding: 4px 24px 24px;
  display: flex;
  flex-direction: column;
  gap: 18px;
}

.bar {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  min-height: 40px;
}

h1 {
  margin: 0;
  font: 600 var(--t-title) / 1.2 var(--din);
}

h2 {
  margin: 0;
  font: 600 15px / 1.3 var(--din);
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

.link.danger {
  color: var(--danger);
  font-weight: 600;
}

.confirm {
  color: var(--text-2);
}

/* --- Jalon 22 : Téléchargements */
.dl {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 14px 16px 14px;
  border-radius: var(--r-panel);
  background: var(--surface);
  border: 1px solid var(--rule);
}

.dl.off {
  opacity: 0.55;
}

.dl-head {
  display: flex;
  align-items: baseline;
  gap: 12px;
}

.dl-new {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: var(--t-small);
  color: var(--text-2);
}

.dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--new);
}

.dl-body {
  display: grid;
  grid-template-columns: minmax(0, 1.4fr) minmax(220px, 1fr);
  gap: 16px;
}

.dl-body:has(.dl-list:only-child) {
  grid-template-columns: minmax(0, 1fr);
}

.dl-list {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.dl-item {
  display: flex;
  align-items: center;
  gap: 8px;
  height: 30px;
  padding: 0 8px 0 2px;
  border: 0;
  border-radius: var(--r-row);
  background: transparent;
  text-align: left;
  cursor: pointer;
  min-width: 0;
}

.dl-item:hover {
  background: var(--hover);
}

.dl-dot {
  flex: none;
  width: 6px;
  height: 6px;
  border-radius: 50%;
}

.dl-dot.on {
  background: var(--new);
}

.dl-ico {
  flex: none;
  width: 18px;
  height: 18px;
}

.dl-ico.ext {
  width: 26px;
  height: 16px;
  font: 600 9px / 15px var(--din);
  text-align: center;
  text-transform: uppercase;
  border-radius: 3px;
  color: var(--text-2);
  border: 1px solid currentColor;
}

.dl-ico.ext[data-family="pdf"] {
  color: var(--f-pdf);
}

.dl-ico.ext[data-family="office"] {
  color: var(--f-office);
}

.dl-ico.ext[data-family="code"] {
  color: var(--f-code);
}

.dl-ico.ext[data-family="image"] {
  color: var(--f-image);
}

.dl-name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.dl-versions {
  flex: none;
  font: var(--t-xs) / 16px var(--din);
  color: var(--text-2);
  border: 1px solid var(--rule-strong);
  border-radius: 9px;
  padding: 0 7px;
}

.dl-when {
  flex: none;
  margin-left: auto;
  padding-left: 10px;
  font: var(--t-small) / 1 var(--din);
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.dl-when.busy {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--accent);
}

.pulse {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--accent);
  animation: pulse 1.4s ease-in-out infinite;
}

.dl-when.paused,
.dl-when.interrupted {
  color: var(--text-2);
}

.dl-item.awaiting {
  cursor: default;
}

.dl-item.awaiting:hover {
  background: transparent;
}

/* La barre de progression (taille totale inconnue : un trait qui glisse). */
.dl-bar {
  position: relative;
  width: 80px;
  height: 4px;
  border-radius: 2px;
  overflow: hidden;
  background: color-mix(in srgb, var(--accent) 18%, transparent);
}

.dl-bar::after {
  content: "";
  position: absolute;
  inset: 0 auto 0 0;
  width: var(--p);
  background: currentColor;
}

.dl-bar.unknown::after {
  width: 30%;
  animation: dl-slide 1.6s ease-in-out infinite;
}

@keyframes dl-slide {
  from {
    left: -30%;
  }
  to {
    left: 100%;
  }
}

@media (prefers-reduced-motion: reduce) {
  .dl-bar.unknown::after {
    animation: none;
    width: 100%;
    opacity: 0.4;
  }
}

@keyframes pulse {
  50% {
    opacity: 0.25;
  }
}

@media (prefers-reduced-motion: reduce) {
  .pulse {
    animation: none;
  }
}

.dl-side {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding-left: 16px;
  border-left: 1px solid var(--rule);
}

.dl-tip {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 10px 12px;
  border-radius: var(--r-field);
  background: var(--deep);
  border: 1px solid var(--rule);
  font-size: var(--t-small);
  color: var(--text-2);
}

.dl-tip b {
  font: 600 var(--t-body) / 1.2 var(--din);
  color: var(--text);
}

.dl-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.dl-actions button {
  height: 26px;
  padding: 0 10px;
  font-size: var(--t-small);
}

@media (max-width: 860px) {
  .dl-body {
    grid-template-columns: minmax(0, 1fr);
  }

  .dl-side {
    padding-left: 0;
    border-left: 0;
  }
}

/* --- Ce PC */
.pc {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 14px 16px 16px;
  border-radius: var(--r-panel);
  background: var(--surface);
  border: 1px solid var(--rule);
}

.places {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
}

.place-wrap {
  flex: 1 1 150px;
  max-width: 260px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.place {
  height: 48px;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 14px 0 10px;
  border: 1px solid transparent;
  border-radius: var(--r-field);
  background: var(--chip);
  text-align: left;
  cursor: pointer;
}

.place:hover {
  border-color: var(--rule-strong);
}

.place.target,
.card.target {
  box-shadow: 0 0 0 2px var(--subject);
}

.place.missing,
.card.missing {
  opacity: 0.55;
}

.place-icon {
  width: 28px;
  height: 28px;
  flex: none;
  object-fit: contain;
}

.place-icon.fallback {
  border-radius: 4px;
  background: var(--folder);
}

.place-name {
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.drives {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
  gap: 10px;
}

.drive {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 12px 14px;
  border: 1px solid transparent;
  border-radius: var(--r-field);
  background: var(--chip);
  text-align: left;
  cursor: pointer;
}

.drive:hover {
  border-color: var(--rule-strong);
}

.disk {
  width: 26px;
  height: 26px;
  flex: none;
  fill: none;
  stroke: var(--text-2);
  stroke-width: 1.6;
  stroke-linecap: round;
}

.drive-body {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.drive-name {
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.drive-free {
  flex: none;
  font: var(--t-small) / 1.3 var(--din);
  color: var(--text-2);
}

.gauge {
  height: 6px;
  border-radius: 3px;
  background: var(--rule);
  overflow: hidden;
}

.gauge > span {
  display: block;
  height: 100%;
  border-radius: 3px;
  background: var(--neutral);
}

.gauge.full > span {
  background: var(--danger);
}

/* --- Dossiers de cours */
.lower {
  display: flex;
  flex-wrap: wrap;
  gap: 24px;
  align-items: flex-start;
}

.courses {
  flex: 999 1 520px;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.courses-head {
  display: flex;
  align-items: baseline;
  gap: 12px;
}

.courses-head h2 {
  font-size: 22px;
}

.hint {
  color: var(--text-2);
}

.title-edit,
.label-edit {
  min-width: 0;
  border: 1px solid var(--rule-strong);
  border-radius: 6px;
  background: var(--field);
  padding: 3px 7px;
  user-select: text;
}

.title-edit {
  font: 600 20px / 1.2 var(--din);
  width: 280px;
}

.label-edit {
  flex: 1;
  font-weight: 600;
}

.empty {
  margin: 0;
  color: var(--text-2);
}

.cards {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
  gap: 12px;
}

.card {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 12px 14px 12px 16px;
  border-radius: var(--r-tile);
  background: var(--surface);
  border: 1px solid var(--rule);
  box-shadow: inset 4px 0 0 var(--card);
  cursor: pointer;
}

.card:hover {
  border-color: var(--rule-strong);
}

.editing .card {
  cursor: default;
}

.card-head {
  display: flex;
  align-items: center;
  gap: 10px;
}

.card-name {
  flex: 1;
  min-width: 0;
  border: 0;
  padding: 0;
  background: transparent;
  text-align: left;
  font-weight: 600;
  font-size: 14px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  cursor: pointer;
}

.count {
  flex: none;
  font: var(--t-small) / 1.2 var(--din);
  color: var(--text-2);
}

.strip {
  display: flex;
  gap: 6px;
  height: 62px;
}

.mini {
  width: 46px;
  height: 60px;
  flex: none;
  object-fit: cover;
  object-position: top;
  border-radius: 3px;
  border: 1px solid var(--rule);
  background: #ffffff;
}

.mini.icon {
  object-fit: contain;
  padding: 8px;
  background: var(--thumb);
}

.mini.blank {
  display: grid;
  place-items: center;
  font: 600 10px / 1 var(--din);
  text-transform: uppercase;
  color: var(--text-2);
  background: var(--thumb);
}

.last {
  margin: 0;
  color: var(--text-2);
  font-size: var(--t-small);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  min-height: 1.4em;
}

/* --- Outils d'édition */
.tools {
  position: relative;
  display: flex;
  gap: 4px;
  align-items: center;
}

.tools button {
  width: 28px;
  height: 26px;
  display: grid;
  place-items: center;
  border: 1px solid var(--rule);
  border-radius: 6px;
  background: var(--field);
  color: var(--text-2);
  cursor: pointer;
}

.tools button:disabled {
  opacity: 0.35;
  cursor: default;
}

.tools button:hover:not(:disabled) {
  color: var(--text);
}

.tools svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
  stroke-linecap: round;
}

.tools .remove {
  margin-left: auto;
}

.tools .remove:hover {
  color: var(--danger);
  border-color: var(--danger);
}

.swatch {
  width: 14px;
  height: 14px;
  border-radius: 4px;
  display: block;
}

.palette {
  position: absolute;
  left: 0;
  top: 32px;
  z-index: 5;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  width: 196px;
  padding: 8px;
  border-radius: 10px;
  background: var(--raise);
  border: 1px solid var(--rule);
  box-shadow: var(--shadow-menu);
}

.palette .swatch {
  width: 24px;
  height: 24px;
  border: 0;
  border-radius: 6px;
  cursor: pointer;
}

.palette .swatch[aria-checked="true"] {
  outline: 2px solid var(--text);
  outline-offset: 2px;
}

.palette .auto {
  width: auto;
  height: auto;
  border: 0;
  background: transparent;
  color: var(--accent);
}

.add {
  min-height: 48px;
  border: 1px dashed var(--rule-strong);
  border-radius: var(--r-field);
  background: transparent;
  color: var(--text-2);
  padding: 0 16px;
  cursor: pointer;
}

.add:hover {
  color: var(--text);
  border-color: var(--text-2);
}

.card-add {
  min-height: 140px;
  border-radius: var(--r-tile);
}

/* --- Modifiés récemment */
.recent {
  flex: 1 1 260px;
  max-width: 340px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.recent h2 {
  margin-bottom: 6px;
}

.recent-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 7px 8px;
  border: 0;
  border-radius: var(--r-field);
  background: transparent;
  text-align: left;
  cursor: pointer;
}

.recent-item:hover {
  background: var(--hover);
}

.bar-color {
  width: 4px;
  height: 30px;
  flex: none;
  border-radius: 2px;
}

.recent-body {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.recent-name {
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.recent-where {
  color: var(--text-2);
  font-size: var(--t-small);
}

.recent-when {
  flex: none;
  font: var(--t-xs) / 1 var(--din);
  color: var(--text-2);
}
</style>
