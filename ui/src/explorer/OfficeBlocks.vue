<script setup lang="ts">
// Les blocs d'un document Office (jalon 16), sortis d'OfficeView au jalon 19
// pour servir aussi dans chaque cadre d'une diapositive placée. Tout le texte
// passe par l'interpolation de Vue, jamais par `v-html`.
//
// `scale` : dans une diapositive placée, la réduction du texte du cadre
// (1 = aucune) ; les tailles sont alors en points de la diapo, via `--pt`
// (un point, en largeur de conteneur : voir OfficeView). `null` : la lecture
// linéaire, aux tailles de la page.
import { rgbCss, type BlockView, type RunView } from "../api";
import ChartView from "./ChartView.vue";

const props = defineProps<{ blocks: BlockView[]; kind: "word" | "slides" | "sheets"; scale: number | null }>();

/** `A`, `B`… `AA` : l'en-tête des colonnes d'une feuille. */
function columnName(i: number): string {
  let name = "";
  for (let n = i + 1; n > 0; n = Math.floor((n - 1) / 26)) name = String.fromCharCode(65 + ((n - 1) % 26)) + name;
  return name;
}

/** Une taille en centièmes de point de la diapo, réduite par le cadre. */
function pt(size: number | null | undefined): string | undefined {
  if (props.scale === null || !size) return undefined;
  return `calc(var(--pt) * ${((size / 100) * props.scale).toFixed(3)})`;
}

const runClass = (r: RunView) => ({ b: r.bold, i: r.italic, u: r.underline });
// Jalon 20 : la couleur d'un passage, seulement dans une diapositive placée.
const runStyle = (r: RunView) => ({
  fontSize: r.size ? pt(r.size) : undefined,
  color: props.scale !== null && r.color != null ? rgbCss(r.color) : undefined,
});
const headingTag = (b: Extract<BlockView, { type: "heading" }>) => `h${Math.min(6, b.level + 2)}`;
function paraStyle(b: Extract<BlockView, { type: "paragraph" }>) {
  return {
    marginLeft: b.bullet !== null ? `${1.2 + b.bullet * 1.4}em` : undefined,
    textAlign: b.align ?? undefined,
    // 18 pt : la taille par défaut d'une zone de texte de PowerPoint.
    fontSize: props.scale !== null ? pt(b.size ?? 1800) : undefined,
  };
}
</script>

<template>
  <template v-for="(b, bi) in blocks" :key="bi">
    <component :is="headingTag(b)" v-if="b.type === 'heading'" class="heading" :data-level="b.level">
      <span v-for="(r, ri) in b.runs" :key="ri" :class="runClass(r)">{{ r.text }}</span>
    </component>
    <p v-else-if="b.type === 'paragraph'" class="para" :class="{ bullet: b.bullet !== null }" :style="paraStyle(b)">
      <span v-for="(r, ri) in b.runs" :key="ri" :class="runClass(r)" :style="runStyle(r)">{{ r.text }}</span>
    </p>
    <div v-else-if="b.type === 'table'" class="table-wrap" :style="scale !== null ? { fontSize: pt(1400) } : undefined">
      <table>
        <thead v-if="kind === 'sheets'">
          <tr>
            <th class="corner"></th>
            <th v-for="(_, ci) in b.rows[0] ?? []" :key="ci">{{ columnName(ci) }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(row, ri) in b.rows" :key="ri">
            <th v-if="kind === 'sheets'" class="row-n">{{ ri + 1 }}</th>
            <td v-for="(cell, ci) in row" :key="ci">{{ cell }}</td>
          </tr>
        </tbody>
      </table>
    </div>
    <figure v-else-if="b.type === 'image'" class="figure" :class="{ placed: scale !== null }">
      <img v-if="b.url" :src="b.url" alt="" decoding="async" loading="lazy" />
      <span v-else class="lost">image non affichable</span>
    </figure>
    <figure v-else-if="b.type === 'chart'" class="chart" :class="{ placed: scale !== null }">
      <ChartView :chart="b.chart" />
    </figure>
  </template>
</template>

<style scoped>
.heading {
  margin: 1em 0 0.4em;
  line-height: 1.25;
  font-family: var(--din, sans-serif);
}

.heading[data-level="0"] {
  font-size: 28px;
}

.heading[data-level="1"] {
  font-size: 22px;
}

.heading[data-level="2"] {
  font-size: 18px;
}

.para {
  margin: 0 0 0.6em;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.para.bullet {
  position: relative;
}

.para.bullet::before {
  content: "•";
  position: absolute;
  left: -1em;
}

.b {
  font-weight: 700;
}

.i {
  font-style: italic;
}

.u {
  text-decoration: underline;
}

.table-wrap {
  overflow-x: auto;
  margin: 0 0 1em;
}

table {
  border-collapse: collapse;
  font-size: 13px;
}

.table-wrap[style] table {
  font-size: inherit;
}

td,
th {
  border: 1px solid #d0d7de;
  padding: 4px 8px;
  vertical-align: top;
  white-space: pre-wrap;
  text-align: left;
}

/* Excel : une grille sur la page, en-têtes de lignes et de colonnes. */
.sheets td,
.sheets th {
  border-color: var(--rule);
  white-space: nowrap;
  max-width: 320px;
  overflow: hidden;
  text-overflow: ellipsis;
  font-family: var(--din, sans-serif);
}

.sheets th {
  position: sticky;
  top: 0;
  background: var(--chip);
  color: var(--text-2);
  font-weight: 500;
  text-align: center;
}

.sheets .row-n {
  position: sticky;
  left: 0;
}

.figure {
  margin: 0.6em 0 1em;
}

.figure img {
  max-width: 100%;
  max-height: 520px;
  object-fit: contain;
}

.slides .figure img {
  max-height: 240px;
}

/* Une image placée remplit son cadre. */
.figure.placed {
  flex: 1;
  min-height: 0;
  margin: 0;
}

.slides .figure.placed img {
  width: 100%;
  height: 100%;
  max-height: none;
}

/* Jalon 20 : un graphique ; dans une diapositive, il remplit son cadre. */
.chart {
  margin: 0.6em 0 1em;
  max-width: 640px;
  aspect-ratio: 16 / 9;
}

.chart.placed {
  flex: 1;
  min-height: 0;
  max-width: none;
  aspect-ratio: auto;
  margin: 0;
}

.lost {
  font-size: 12px;
  color: #6b7280;
}
</style>
