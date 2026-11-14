<script setup lang="ts">
// L'aperçu en grand (jalon 14), ouvert par Espace : un PDF se feuillette page
// par page (dessinées par le moteur PDF de Windows), une image s'affiche en
// entier, les autres fichiers montrent leur vignette de Windows en grand et,
// s'il y en a, le début de leur texte. ↑ et ↓ passent au fichier voisin,
// ← et → (ou Page préc./suiv.) changent de page, Entrée ouvre, Échap ferme.
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import {
  AUDIO_EXT,
  explorer,
  family,
  media,
  OFFICE_EXT,
  VIDEO_EXT,
  type DocumentView,
  type EntryView,
  type PageView,
  type Preview,
  web,
  type WebInfo,
} from "../api";
import OfficeView from "./OfficeView.vue";
import { fullDate, kind, size, stamp } from "./format";
import { icons } from "./icons";
import { thumbOf, want as wantThumbs } from "./thumbs";

const props = defineProps<{ entry: EntryView; position: string }>();
const emit = defineEmits<{ close: []; open: [page: number | null]; step: [delta: number] }>();

/** Ouvrir : à la page affichée pour un PDF (à partir de 1). */
const openHere = () => emit("open", isPdf.value ? page.value + 1 : null);

const BIG = 1024;
const STRIP = 120;

const isPdf = computed(() => props.entry.ext === "pdf");
const dpr = () => Math.min(2, window.devicePixelRatio || 1);
const pageSize = () => Math.min(1600, Math.round(Math.max(600, window.innerHeight - 140) * dpr()));

// --- PDF
const page = ref(0);
const pageView = ref<PageView | null>(null);
const pageCount = ref(0);
const pageLoading = ref(false);
const strip = ref(new Map<number, string | null>());
let seq = 0;

async function showPage(n: number) {
  if (!isPdf.value) return;
  const mine = ++seq;
  page.value = n;
  pageLoading.value = true;
  const view = await media.pdfPage(props.entry.path, n, pageSize());
  if (mine !== seq) return;
  pageLoading.value = false;
  pageView.value = view;
  if (view.pageCount) pageCount.value = view.pageCount;
  void loadStrip();
  void nextTick(() => document.querySelector(".pages .on")?.scrollIntoView({ block: "nearest" }));
}

/** Les vignettes des pages autour de la page affichée. */
async function loadStrip() {
  const path = props.entry.path;
  const from = Math.max(0, page.value - 6);
  const to = Math.min(pageCount.value, page.value + 7);
  for (let n = from; n < to; n++) {
    if (strip.value.has(n)) continue;
    strip.value.set(n, null);
    const v = await media.pdfPage(path, n, STRIP);
    if (path !== props.entry.path) return;
    strip.value = new Map(strip.value.set(n, v.image));
  }
}

function go(delta: number) {
  const n = page.value + delta;
  if (n >= 0 && (pageCount.value === 0 || n < pageCount.value)) void showPage(n);
}

// --- Autres fichiers
const preview = ref<Preview | null>(null);
let previewSeq = 0;

// Jalon 16 : documents Office lus par IndexFiles, vidéos et sons lus par la
// WebView (protocole `ifmedia`, par morceaux).
const ext = computed(() => props.entry.ext.toLowerCase());
const isOffice = computed(() => OFFICE_EXT.has(ext.value));
const isVideo = computed(() => VIDEO_EXT.has(ext.value));
const isAudio = computed(() => AUDIO_EXT.has(ext.value));
const doc = ref<DocumentView | null>(null);
const mediaSrc = ref<string | null>(null);
const mediaFailed = ref(false);
let docSeq = 0;

async function loadDocument() {
  const mine = ++docSeq;
  const path = props.entry.path;
  try {
    const d = await explorer.document(path);
    if (mine === docSeq) doc.value = d;
  } catch {
    // Illisible : la vignette et le texte extrait restent (comme au jalon 14).
  }
}

async function loadMedia() {
  const mine = ++docSeq;
  const url = await media.url(props.entry.path).catch(() => null);
  if (mine === docSeq) mediaSrc.value = url;
}

// Jalon 16 : la page d'origine (téléchargement) et Norl.
const webInfo = ref<WebInfo | null>(null);
let webSeq = 0;
async function loadWeb() {
  const mine = ++webSeq;
  const info = await web.info(props.entry.path).catch(() => null);
  if (mine === webSeq) webInfo.value = info;
}
const originUrl = computed(() => webInfo.value?.origin?.pageUrl ?? webInfo.value?.origin?.fileUrl ?? null);
const browserName = computed(() => (webInfo.value?.norl ? "Norl" : "le navigateur"));
function openOrigin() {
  if (originUrl.value) void web.open({ url: originUrl.value });
}
function openInNorl() {
  void web.open({ path: props.entry.path });
}

async function load() {
  webInfo.value = null;
  if (!props.entry.dir) void loadWeb();
  pageView.value = null;
  pageCount.value = 0;
  strip.value = new Map();
  preview.value = null;
  doc.value = null;
  mediaSrc.value = null;
  mediaFailed.value = false;
  docSeq += 1;
  if (isPdf.value) {
    void showPage(0);
    return;
  }
  if (isOffice.value) void loadDocument();
  if (isVideo.value || isAudio.value) void loadMedia();
  wantThumbs([{ path: props.entry.path, stamp: props.entry.modified }], BIG, "viewer");
  const mine = ++previewSeq;
  const p = await explorer.preview(mine, props.entry.path);
  if (mine === previewSeq) preview.value = p;
}

watch(() => props.entry.path, load, { immediate: true });

const big = computed(() => thumbOf(props.entry.path, BIG, props.entry.modified));
const typeName = computed(() =>
  props.entry.dir ? kind(props.entry) : (icons.get(props.entry.icon)?.typeName ?? kind(props.entry)),
);

const info = computed(() => {
  const parts = [typeName.value];
  if (!props.entry.dir) parts.push(size(props.entry.size));
  if (isPdf.value && pageCount.value) parts.push(`${pageCount.value} page${pageCount.value > 1 ? "s" : ""}`);
  if (preview.value?.children != null) parts.push(`${preview.value.children} éléments`);
  parts.push(`modifié le ${stamp(props.entry.modified)}`);
  return parts;
});

// --- Clavier (prioritaire sur celui de l'explorateur)
function onKey(e: KeyboardEvent) {
  const k = e.key;
  const handled = (() => {
    if (k === "Escape" || k === " ") return emit("close"), true;
    if (k === "Enter") return openHere(), true;
    if (k === "ArrowDown") return emit("step", 1), true;
    if (k === "ArrowUp") return emit("step", -1), true;
    if (isPdf.value) {
      if (k === "ArrowRight" || k === "PageDown") return go(1), true;
      if (k === "ArrowLeft" || k === "PageUp") return go(-1), true;
      if (k === "Home") return void showPage(0), true;
      if (k === "End" && pageCount.value) return void showPage(pageCount.value - 1), true;
    } else {
      if (k === "ArrowRight") return emit("step", 1), true;
      if (k === "ArrowLeft") return emit("step", -1), true;
    }
    return false;
  })();
  if (handled) {
    e.preventDefault();
    e.stopPropagation();
  }
}

const dialog = ref<HTMLElement | null>(null);
onMounted(() => {
  window.addEventListener("keydown", onKey, true);
  dialog.value?.focus();
});
onUnmounted(() => window.removeEventListener("keydown", onKey, true));

// Molette : une page par cran, mais un pavé tactile envoie des dizaines
// d'événements par geste : on cumule, et au plus une page toutes les 250 ms.
let wheelSum = 0;
let wheelAt = 0;
function onWheel(e: WheelEvent) {
  if (!isPdf.value) return;
  wheelSum += e.deltaY;
  const now = Date.now();
  if (Math.abs(wheelSum) < 60 || now - wheelAt < 250) return;
  go(wheelSum > 0 ? 1 : -1);
  wheelSum = 0;
  wheelAt = now;
}
</script>

<template>
  <div class="veil" @mousedown.self="emit('close')">
    <div ref="dialog" class="viewer" role="dialog" aria-modal="true" :aria-label="`Aperçu de ${entry.name}`" tabindex="-1">
      <header class="head">
        <div class="titles">
          <h2 :title="entry.path">{{ entry.name }}</h2>
          <p class="info" :title="fullDate(entry.modified)">
            <span v-for="part in info" :key="part">{{ part }}</span>
          </p>
          <p v-if="webInfo?.origin?.host" class="origin">
            Téléchargé depuis <strong>{{ webInfo.origin.host }}</strong>
            <button class="link" :title="originUrl ?? undefined" @click="openOrigin">Ouvrir la page dans {{ browserName }}</button>
          </p>
        </div>
        <span class="position">{{ position }}</span>
        <button v-if="webInfo?.norl && webInfo.opens" class="secondary" @click="openInNorl">Ouvrir dans Norl</button>
        <button class="primary" @click="openHere">
          {{ isPdf && page > 0 ? `Ouvrir à la page ${page + 1}` : "Ouvrir" }}
        </button>
        <button class="close" aria-label="Fermer l'aperçu (Échap)" @click="emit('close')">
          <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3 3 9" /></svg>
        </button>
      </header>

      <div v-if="isPdf" class="body pdf" @wheel.passive="onWheel">
        <nav v-if="pageCount > 1" class="pages" aria-label="Pages">
          <button
            v-for="n in pageCount"
            :key="n"
            :class="{ on: n - 1 === page }"
            :aria-label="`Page ${n}`"
            :aria-current="n - 1 === page ? 'page' : undefined"
            @click="showPage(n - 1)"
          >
            <img v-if="strip.get(n - 1)" :src="strip.get(n - 1)!" alt="" />
            <span v-else class="blank"></span>
            <span class="n">{{ n }}</span>
          </button>
        </nav>
        <div class="stage">
          <img v-if="pageView?.image" class="page" :src="pageView.image" :alt="`Page ${page + 1}`" />
          <p v-else-if="!pageLoading" class="note">Ce PDF ne peut pas être affiché (resté dans le nuage, protégé par un mot de passe, ou abîmé).</p>
          <div v-if="pageCount > 1" class="pager">
            <button :disabled="page === 0" aria-label="Page précédente" @click="go(-1)">
              <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M7.5 2.5 4 6l3.5 3.5" /></svg>
            </button>
            <span>Page {{ page + 1 }} sur {{ pageCount }}</span>
            <button :disabled="page >= pageCount - 1" aria-label="Page suivante" @click="go(1)">
              <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 2.5 8 6l-3.5 3.5" /></svg>
            </button>
          </div>
        </div>
      </div>

      <div v-else-if="doc" class="body doc">
        <OfficeView :doc="doc" />
      </div>

      <div v-else class="body other">
        <div class="stage">
          <video
            v-if="isVideo && mediaSrc && !mediaFailed"
            class="video"
            :src="mediaSrc"
            controls
            preload="metadata"
            @error="mediaFailed = true"
          ></video>
          <div v-else-if="isAudio && mediaSrc && !mediaFailed" class="audio">
            <img v-if="big?.image" class="icon" :src="big.image" alt="" />
            <audio :src="mediaSrc" controls preload="metadata" @error="mediaFailed = true"></audio>
          </div>
          <img v-else-if="preview?.image" class="full-image" :src="preview.image" :alt="entry.name" />
          <img v-else-if="big?.image && big.real" class="page" :src="big.image" :alt="entry.name" />
          <img v-else-if="big?.image" class="icon" :src="big.image" alt="" />
          <p v-else class="note">Lecture…</p>
        </div>
        <div v-if="preview?.text" class="text-side">
          <pre class="text" :data-family="family(entry.ext)">{{ preview.text }}<span v-if="preview.truncated" class="more">…</span></pre>
        </div>
        <p v-else-if="preview?.note && !big?.real && !preview?.image" class="side-note">{{ preview.note }}</p>
        <p v-if="mediaFailed" class="side-note">Ce format n'est pas lisible ici : Entrée l'ouvre dans son programme.</p>
      </div>

      <footer class="keys">
        <span><kbd>↑</kbd> <kbd>↓</kbd> fichier voisin</span>
        <span v-if="isPdf"><kbd>←</kbd> <kbd>→</kbd> page</span>
        <span><kbd>Entrée</kbd> ouvrir</span>
        <span><kbd>Échap</kbd> fermer</span>
      </footer>
    </div>
  </div>
</template>

<style scoped>
.veil {
  position: fixed;
  inset: 0;
  z-index: 40;
  display: grid;
  place-items: center;
  background: var(--scrim);
}

.viewer {
  width: min(1180px, calc(100vw - 48px));
  height: calc(100vh - 48px);
  display: flex;
  flex-direction: column;
  border-radius: var(--r-dialog);
  background: var(--surface);
  border: 1px solid var(--rule);
  box-shadow: var(--shadow-dialog);
  overflow: hidden;
  outline: none;
}

.head {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 12px 14px 12px 18px;
  border-bottom: 1px solid var(--rule);
}

.titles {
  flex: 1;
  min-width: 0;
}

h2 {
  margin: 0;
  font: 600 16px / 1.3 var(--din);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.origin {
  margin: 2px 0 0;
  font-size: var(--t-small);
  color: var(--text-2);
  display: flex;
  gap: 6px;
  align-items: baseline;
  flex-wrap: wrap;
}

.origin strong {
  color: var(--text);
  font-weight: 600;
}

.origin .link {
  border: 0;
  padding: 0;
  background: none;
  color: var(--subject, var(--accent));
  text-decoration: underline;
  cursor: pointer;
  font: inherit;
}

.info {
  margin: 2px 0 0;
  display: flex;
  flex-wrap: wrap;
  gap: 4px 14px;
  font: var(--t-small) / 1.3 var(--din);
  color: var(--text-2);
}

.position {
  font: var(--t-small) / 1 var(--din);
  color: var(--text-2);
}

.close {
  width: 34px;
  height: 34px;
  display: grid;
  place-items: center;
  border: 0;
  border-radius: 8px;
  background: transparent;
  color: var(--text-2);
  cursor: pointer;
}

.close:hover {
  background: var(--hover);
  color: var(--text);
}

.close svg,
.pager svg {
  width: 12px;
  height: 12px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
  stroke-linecap: round;
}

.body {
  flex: 1;
  min-height: 0;
  display: flex;
  background: var(--deep);
}

.pages {
  width: 96px;
  flex: none;
  overflow-y: auto;
  padding: 10px 8px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  border-right: 1px solid var(--rule);
}

.pages button {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 3px;
  border: 0;
  background: transparent;
  cursor: pointer;
  padding: 2px;
}

.pages img,
.pages .blank {
  width: 64px;
  min-height: 48px;
  border-radius: 2px;
  background: #ffffff;
}

.pages .on img,
.pages .on .blank {
  outline: 2px solid var(--subject);
  outline-offset: 2px;
}

.n {
  font: var(--t-xs) / 1 var(--din);
  color: var(--text-2);
}

.stage {
  flex: 1;
  min-width: 0;
  position: relative;
  display: grid;
  place-items: center;
  padding: 18px;
  overflow: hidden;
}

.page,
.full-image {
  /* Hauteur bornée sur la fenêtre (cadre de l'aperçu, en-tête, pied) : une
     page rendue plus haute que la zone (écran à 150 %) ne déborde pas. */
  max-width: 100%;
  max-height: calc(100vh - 48px - 170px);
  width: auto;
  height: auto;
  object-fit: contain;
  border-radius: 3px;
  box-shadow: 0 2px 12px rgb(0 0 0 / 0.3);
}

.full-image {
  box-shadow: none;
}

/* Jalon 16 : vidéos et sons, lus par la WebView. */
.video {
  max-width: 100%;
  max-height: calc(100vh - 48px - 170px);
  border-radius: 6px;
  background: #000000;
}

.audio {
  display: grid;
  justify-items: center;
  gap: 18px;
}

.audio audio {
  width: min(520px, 80vw);
}

/* Jalon 16 : un document Office, dessiné par OfficeView. */
.body.doc {
  display: flex;
  min-height: 0;
}

.icon {
  width: 160px;
  height: 160px;
  object-fit: contain;
}

.pager {
  position: absolute;
  left: 50%;
  bottom: 14px;
  transform: translateX(-50%);
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 4px 6px;
  border-radius: 10px;
  background: var(--raise);
  border: 1px solid var(--rule);
  box-shadow: var(--shadow-menu);
  font: var(--t-small) / 1 var(--din);
}

.pager button {
  width: 28px;
  height: 26px;
  display: grid;
  place-items: center;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text);
  cursor: pointer;
}

.pager button:disabled {
  opacity: 0.35;
  cursor: default;
}

.text-side {
  width: min(46%, 520px);
  flex: none;
  overflow-y: auto;
  padding: 18px 20px;
  border-left: 1px solid var(--rule);
  background: var(--surface);
  user-select: text;
}

.text {
  margin: 0;
  font: 14px / 1.6 var(--read);
  white-space: pre-wrap;
  word-break: break-word;
}

.text[data-family="code"] {
  font: 12.5px / 1.55 var(--code);
}

.more,
.note,
.side-note {
  color: var(--text-2);
}

.side-note {
  align-self: center;
  margin: 0 24px;
}

.keys {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 18px;
  padding: 8px 18px;
  border-top: 1px solid var(--rule);
  font-size: var(--t-small);
  color: var(--text-2);
}
</style>
