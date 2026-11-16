<script setup lang="ts">
// L'aperçu Office maison (jalon 16) : un DOCX, un PPTX ou un XLSX lu par
// IndexFiles lui-même (sans Office), dessiné ici bloc par bloc (OfficeBlocks).
// Tout le texte passe par l'interpolation de Vue, jamais par `v-html` : un
// document piégé ne peut rien injecter dans la page. Ce n'est pas la mise en
// page exacte de Word, mais tout le contenu, lisible.
//
// Jalon 19 : une diapositive dont chaque forme a une place (`layout`) est
// dessinée à l'échelle, chaque cadre à sa place. `--pt` vaut un point de la
// diapo en largeur du conteneur (`cqw`) : les tailles suivent la largeur de
// l'aperçu. Sinon, la lecture linéaire du jalon 16.
//
// Jalon 20 : couleurs, fonds et formes simples sans texte, reçus en nombres
// `0xRRGGBB` (jamais en texte du document), quand la diapo en a (`background`).
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { rgbCss, type DocumentView, type FrameView, type LayoutView, type SectionView } from "../api";
import OfficeBlocks from "./OfficeBlocks.vue";

const props = defineProps<{ doc: DocumentView }>();

/** Feuille affichée (classeur). */
const sheet = ref(0);
watch(
  () => props.doc.path,
  () => (sheet.value = 0),
);

const shownSections = computed(() =>
  props.doc.kind === "sheets" ? props.doc.sections.slice(sheet.value, sheet.value + 1) : props.doc.sections,
);

const isEmpty = computed(() => props.doc.sections.every((s) => !s.title && s.blocks.length === 0));

const placed = (s: SectionView): LayoutView | null => (props.doc.kind === "slides" ? s.layout : null);

function canvasStyle(l: LayoutView) {
  return { aspectRatio: `${l.width} / ${l.height}`, "--pt": `${(100 / l.width).toFixed(5)}cqw` };
}

function frameStyle(l: LayoutView, f: FrameView) {
  // Jalon 20 : un point de la diapo, en `--pt`, pour l'épaisseur et les coins.
  const pt = (n: number) => `calc(var(--pt) * ${n.toFixed(3)})`;
  const shortSide = Math.min((f.w / 10_000) * l.width, (f.h / 10_000) * l.height);
  return {
    left: `${f.x / 100}%`,
    top: `${f.y / 100}%`,
    width: `${f.w / 100}%`,
    height: `${f.h / 100}%`,
    // `safe` : un texte trop long déborde vers le bas, jamais au-dessus du cadre.
    justifyContent: f.anchor === "middle" ? "safe center" : f.anchor === "bottom" ? "safe flex-end" : "flex-start",
    backgroundColor: f.fill != null ? rgbCss(f.fill) : undefined,
    border: f.line ? `${pt(Math.max(f.line.width / 100, 0.25))} solid ${rgbCss(f.line.color)}` : undefined,
    // Le rectangle arrondi de PowerPoint : un sixième du petit côté.
    borderRadius: f.geometry === "ellipse" ? "50%" : f.geometry === "roundRect" ? pt(shortSide / 6) : undefined,
    color: f.textColor != null ? rgbCss(f.textColor) : undefined,
  };
}

/** Le fond de la diapo (jalon 20) ; sans couleurs, le blanc de la feuille. */
const slideStyle = (l: LayoutView) => (l.background != null ? { backgroundColor: rgbCss(l.background) } : undefined);

const scaleOf = (f: FrameView) => f.fontScale / 100_000;

function titleStyle(l: LayoutView, f: FrameView) {
  return { fontSize: `calc(var(--pt) * ${((l.titleSize / 100) * scaleOf(f)).toFixed(3)})` };
}

// Une diapositive placée dont un cadre déborde (texte plus long que prévu,
// polices différentes de celles de PowerPoint) s'allonge au lieu d'être
// coupée, comme la lecture linéaire du jalon 16. Mesuré après le dessin, et
// de nouveau quand la largeur change (les tailles suivent la largeur).
const root = ref<HTMLElement | null>(null);

function fit() {
  for (const slide of root.value?.querySelectorAll<HTMLElement>(".slide") ?? []) {
    const canvas = slide.firstElementChild as HTMLElement | null;
    if (!canvas) continue;
    slide.style.paddingBottom = "";
    let bottom = canvas.clientHeight;
    for (const frame of canvas.querySelectorAll<HTMLElement>(":scope > .frame")) {
      bottom = Math.max(bottom, frame.offsetTop + frame.scrollHeight);
    }
    // La diapo garde son rapport exact ; son enveloppe s'allonge d'autant.
    const extra = Math.ceil(bottom - canvas.clientHeight);
    if (extra > 1) slide.style.paddingBottom = `${extra}px`;
  }
}

let observer: ResizeObserver | null = null;
onMounted(() => {
  observer = new ResizeObserver(() => fit());
  if (root.value) observer.observe(root.value);
  void document.fonts?.ready.then(fit);
  fit();
});
onBeforeUnmount(() => observer?.disconnect());
watch(
  () => [props.doc, sheet.value],
  () => void nextTick(fit),
);
</script>

<template>
  <div ref="root" class="office" :class="doc.kind">
    <nav v-if="doc.kind === 'sheets' && doc.sections.length > 1" class="sheets" aria-label="Feuilles">
      <button
        v-for="(s, i) in doc.sections"
        :key="i"
        :class="{ on: i === sheet }"
        :aria-pressed="i === sheet"
        @click="sheet = i"
      >
        {{ s.title || `Feuille ${i + 1}` }}
      </button>
    </nav>

    <p v-if="isEmpty" class="note">Ce document ne contient pas de texte à montrer.</p>

    <template v-for="(s, si) in shownSections" :key="si">
      <section v-if="placed(s)" class="section placed" :aria-label="`Diapositive ${si + 1}`">
        <span class="n">{{ si + 1 }}</span>
        <div class="slide" :style="slideStyle(placed(s)!)">
          <div class="canvas" :style="canvasStyle(placed(s)!)">
            <div v-for="(f, fi) in placed(s)!.frames" :key="fi" class="frame" :style="frameStyle(placed(s)!, f)">
              <h3 v-if="f.title && s.title" class="frame-title" :style="titleStyle(placed(s)!, f)">{{ s.title }}</h3>
              <OfficeBlocks :blocks="s.blocks.slice(f.start, f.end)" :kind="doc.kind" :scale="scaleOf(f)" />
            </div>
          </div>
        </div>
      </section>
      <section
        v-else
        class="section"
        :aria-label="doc.kind === 'slides' ? `Diapositive ${si + 1}` : (s.title ?? undefined)"
      >
        <header v-if="doc.kind === 'slides'" class="slide-head">
          <span class="n">{{ si + 1 }}</span>
          <h3 v-if="s.title" class="slide-title">{{ s.title }}</h3>
        </header>
        <OfficeBlocks :blocks="s.blocks" :kind="doc.kind" :scale="null" />
      </section>
    </template>

    <p v-if="doc.truncated || doc.skippedImages || doc.skippedCharts" class="note">
      <template v-if="doc.truncated">Document coupé pour l'aperçu (trop long). </template>
      <template v-if="doc.skippedImages">
        {{ doc.skippedImages }} image{{ doc.skippedImages > 1 ? "s" : "" }} non affichable{{ doc.skippedImages > 1 ? "s" : "" }}
        (dessins de Windows, ou trop grandes).
      </template>
      <template v-if="doc.skippedCharts">
        {{ doc.skippedCharts }} graphique{{ doc.skippedCharts > 1 ? "s" : "" }} non montré{{ doc.skippedCharts > 1 ? "s" : "" }}
        (combinés, nuages de points, ou graphiques récents d'Office).
      </template>
      Entrée ouvre le fichier dans son programme.
    </p>
  </div>
</template>

<style scoped>
.office {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: 24px;
  background: var(--deep);
}

/* Word : une feuille blanche, comme du papier, même en thème sombre. */
.word .section {
  max-width: 760px;
  margin: 0 auto;
  padding: 48px 56px;
  background: #ffffff;
  color: #1f2328;
  border-radius: 3px;
  box-shadow: 0 1px 4px rgb(0 0 0 / 0.25);
  font: 15px / 1.55 var(--sitka, Georgia, serif);
}

/* PowerPoint : des diapositives au format 16:9, l'une sous l'autre. */
.slides .section {
  max-width: 820px;
  /* Environ 16:9 à vide ; une diapositive plus chargée s'allonge au lieu d'être coupée. */
  min-height: 440px;
  margin: 0 auto 20px;
  padding: 28px 36px;
  background: #ffffff;
  color: #1f2328;
  border-radius: 4px;
  box-shadow: 0 1px 4px rgb(0 0 0 / 0.25);
  font: 15px / 1.45 var(--din, sans-serif);
}

.slide-head {
  display: flex;
  align-items: baseline;
  gap: 12px;
  margin-bottom: 12px;
}

.slide-head .n {
  font: 600 11px / 1 var(--din, sans-serif);
  color: #6b7280;
}

.slide-title {
  margin: 0;
  font: 700 24px / 1.2 var(--din, sans-serif);
}

/* Excel : une grille sur la page, en-têtes de lignes et de colonnes. */
.sheets .section {
  background: var(--surface);
  color: var(--text);
  padding: 14px 16px;
  border-radius: 4px;
}

.sheets nav {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
  margin: 0 0 12px;
}

.sheets nav button {
  padding: 4px 10px;
  border-radius: 6px;
  border: 1px solid var(--rule);
  background: var(--surface);
  color: var(--text);
}

.sheets nav button.on {
  border-color: var(--subject, var(--accent));
  background: var(--sel);
}

/* Jalon 19 : une diapositive placée, à l'échelle de l'aperçu. */
.slides .section.placed {
  min-height: 0;
  padding: 0;
  background: none;
  box-shadow: none;
}

.placed > .n {
  display: block;
  margin: 0 0 6px;
  font: 600 11px / 1 var(--din, sans-serif);
  color: var(--text-2);
}

.slide {
  overflow: hidden;
  background: #ffffff;
  color: #1f2328;
  border-radius: 4px;
  box-shadow: 0 1px 4px rgb(0 0 0 / 0.25);
  line-height: 1.2;
}

.canvas {
  position: relative;
  container-type: inline-size;
}

.frame {
  position: absolute;
  display: flex;
  flex-direction: column;
  box-sizing: border-box;
  /* Les marges intérieures par défaut de PowerPoint : 7,2 pt et 3,6 pt. */
  padding: calc(var(--pt) * 3.6) calc(var(--pt) * 7.2);
}

.frame-title {
  margin: 0;
  font-weight: 600;
  line-height: 1.1;
}

.frame :deep(.para) {
  margin: 0 0 0.3em;
}

.note {
  max-width: 760px;
  margin: 16px auto 0;
  font-size: var(--t-small);
  color: var(--text-2);
  text-align: center;
}
</style>
