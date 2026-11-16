<script setup lang="ts">
// Un graphique d'Office (jalon 20), dessiné en SVG par les gabarits de Vue :
// ni bibliothèque, ni `v-html`. Les données viennent de la copie que le
// graphique garde de ses cellules (lue par le cœur, `extract/chart.rs`).
// Barres, histogrammes, courbes, aires (groupés, empilés, à 100 %), secteurs
// et anneaux. Le texte (titre, catégories, séries) passe par l'interpolation.
import { computed } from "vue";
import { rgbCss, type ChartView } from "../api";

const props = defineProps<{ chart: ChartView }>();

const W = 640;
const H = 360;
/** Les couleurs d'accentuation du thème Office, si le document n'en donne pas. */
const OFFICE = [0x4472c4, 0xed7d31, 0xa5a5a5, 0xffc000, 0x5b9bd5, 0x70ad47];

const isPie = computed(() => props.chart.kind === "pie" || props.chart.kind === "doughnut");
const horizontal = computed(() => props.chart.kind === "bar");
const n = computed(() => props.chart.categories.length);

const seriesColor = (i: number) => rgbCss(props.chart.series[i]?.color ?? OFFICE[i % OFFICE.length]);
const pointColor = (j: number) => rgbCss(props.chart.series[0]?.pointColors[j] ?? OFFICE[j % OFFICE.length]);

const number = new Intl.NumberFormat("fr-FR", { maximumFractionDigits: 2 });
function short(text: string, max = 14): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

// Zone du tracé : place du titre en haut, de la légende en bas, des valeurs à gauche.
const top = computed(() => (props.chart.title ? 34 : 12));
const legendItems = computed(() =>
  isPie.value
    ? props.chart.categories.map((c, j) => ({ label: c || `${j + 1}`, color: pointColor(j) }))
    : props.chart.series.length > 1
      ? props.chart.series.map((s, i) => ({ label: s.name || `Série ${i + 1}`, color: seriesColor(i) }))
      : [],
);
const bottom = computed(() => H - (legendItems.value.length ? 30 : 8) - (isPie.value ? 0 : 28));
const left = computed(() => (horizontal.value ? 96 : 52));
const right = W - 16;

/** Valeur affichée d'un point : empilée à 100 %, c'est une part. */
function value(i: number, j: number): number {
  const v = props.chart.series[i]?.values[j] ?? 0;
  if (props.chart.grouping !== "percent") return v;
  const total = props.chart.series.reduce((sum, s) => sum + Math.abs(s.values[j] ?? 0), 0);
  return total ? (v / total) * 100 : 0;
}

const stacked = computed(() => props.chart.grouping !== "clustered");

/** Les bornes de l'axe des valeurs, et ses graduations « rondes ». */
const scale = computed(() => {
  let lo = 0;
  let hi = 0;
  for (let j = 0; j < n.value; j++) {
    let pos = 0;
    let neg = 0;
    props.chart.series.forEach((s, i) => {
      if (s.values[j] == null) return;
      const v = value(i, j);
      if (stacked.value) {
        if (v >= 0) pos += v;
        else neg += v;
      } else {
        hi = Math.max(hi, v);
        lo = Math.min(lo, v);
      }
    });
    hi = Math.max(hi, pos);
    lo = Math.min(lo, neg);
  }
  if (hi === lo) hi = lo + 1;
  const raw = (hi - lo) / 5;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((k) => k * mag).find((s) => s >= raw) ?? raw;
  const min = Math.floor(lo / step) * step;
  const max = Math.ceil(hi / step) * step;
  const ticks: number[] = [];
  for (let t = min; t <= max + step / 2; t += step) ticks.push(Math.round(t / step) * step);
  return { min, max, ticks };
});

/** Position d'une valeur sur l'axe des valeurs (y vertical, x horizontal). */
function pos(v: number): number {
  const { min, max } = scale.value;
  const f = (v - min) / (max - min || 1);
  return horizontal.value ? left.value + f * (right - left.value) : bottom.value - f * (bottom.value - top.value);
}

/** La bande d'une catégorie : début et largeur, sur l'axe des catégories. */
function band(j: number): [number, number] {
  const [a, b] = horizontal.value ? [top.value, bottom.value] : [left.value, right];
  const w = (b - a) / Math.max(n.value, 1);
  // Comme Office : en barres horizontales, la première catégorie est en bas.
  const k = horizontal.value ? n.value - 1 - j : j;
  return [a + k * w, w];
}

const tickLabel = (t: number) => (props.chart.grouping === "percent" ? `${number.format(t)} %` : number.format(t));

/** Une étiquette de catégorie sur `every` (quand elles sont trop nombreuses). */
const every = computed(() => Math.max(1, Math.ceil(n.value / (horizontal.value ? 14 : 10))));

interface Rect {
  key: string;
  x: number;
  y: number;
  w: number;
  h: number;
  color: string;
  label: string;
}

const bars = computed<Rect[]>(() => {
  if (props.chart.kind !== "bar" && props.chart.kind !== "column") return [];
  const out: Rect[] = [];
  const count = props.chart.series.length;
  for (let j = 0; j < n.value; j++) {
    const [start, width] = band(j);
    let pos0 = 0;
    let neg0 = 0;
    props.chart.series.forEach((s, i) => {
      if (s.values[j] == null) return;
      const v = value(i, j);
      let from = 0;
      let to = v;
      let offset = start + width * 0.15;
      let thick = width * 0.7;
      if (stacked.value) {
        from = v >= 0 ? pos0 : neg0;
        to = from + v;
        if (v >= 0) pos0 = to;
        else neg0 = to;
      } else {
        thick = (width * 0.7) / count;
        offset += i * thick;
      }
      const [p, q] = [pos(from), pos(to)];
      const label = `${s.name ? `${s.name} : ` : ""}${props.chart.categories[j] ?? ""} = ${number.format(s.values[j] ?? 0)}`;
      out.push(
        horizontal.value
          ? { key: `${i}-${j}`, x: Math.min(p, q), y: offset, w: Math.abs(q - p), h: thick, color: seriesColor(i), label }
          : { key: `${i}-${j}`, x: offset, y: Math.min(p, q), w: thick, h: Math.abs(q - p), color: seriesColor(i), label },
      );
    });
  }
  return out;
});

/** Courbes et aires : un tracé par série (empilées : cumulées). */
const lines = computed(() => {
  if (props.chart.kind !== "line" && props.chart.kind !== "area") return [];
  const base = new Array<number>(n.value).fill(0);
  return props.chart.series.map((s, i) => {
    const points: [number, number][] = [];
    const lower: [number, number][] = [];
    const segments: string[] = [];
    let current = "";
    for (let j = 0; j < n.value; j++) {
      const [start, width] = band(j);
      const x = start + width / 2;
      if (s.values[j] == null) {
        if (current) segments.push(current);
        current = "";
        continue;
      }
      const from = stacked.value ? base[j] : 0;
      const to = from + value(i, j);
      if (stacked.value) base[j] = to;
      points.push([x, pos(to)]);
      lower.push([x, pos(from)]);
      current += `${current ? "L" : "M"}${x.toFixed(1)},${pos(to).toFixed(1)}`;
    }
    if (current) segments.push(current);
    const area =
      props.chart.kind === "area" && points.length > 1
        ? [...points, ...lower.reverse()].map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(" ")
        : "";
    return { key: i, color: seriesColor(i), path: segments.join(""), points, area, name: s.name };
  });
});

/** Secteurs : la première série, chaque catégorie une part. */
const slices = computed(() => {
  if (!isPie.value) return [];
  const values = (props.chart.series[0]?.values ?? []).map((v) => Math.max(0, v ?? 0));
  const total = values.reduce((a, b) => a + b, 0);
  if (!total) return [];
  const cx = W / 2;
  const cy = (top.value + bottom.value) / 2;
  const r = Math.min(bottom.value - top.value, W) / 2 - 4;
  const inner = props.chart.kind === "doughnut" ? r * 0.5 : 0;
  let angle = -Math.PI / 2;
  const at = (a: number, radius: number) => `${(cx + radius * Math.cos(a)).toFixed(2)},${(cy + radius * Math.sin(a)).toFixed(2)}`;
  return values.flatMap((v, j) => {
    if (!v) return [];
    const sweep = (v / total) * Math.PI * 2;
    const a0 = angle;
    const a1 = angle + Math.min(sweep, Math.PI * 2 - 1e-4);
    angle += sweep;
    const large = a1 - a0 > Math.PI ? 1 : 0;
    const d = inner
      ? `M${at(a0, r)}A${r},${r} 0 ${large} 1 ${at(a1, r)}L${at(a1, inner)}A${inner},${inner} 0 ${large} 0 ${at(a0, inner)}Z`
      : `M${cx},${cy}L${at(a0, r)}A${r},${r} 0 ${large} 1 ${at(a1, r)}Z`;
    const label = `${props.chart.categories[j] ?? ""} : ${number.format(v)} (${number.format((v / total) * 100)} %)`;
    return [{ key: j, d, color: pointColor(j), label }];
  });
});

/** Légende : centrée, en une ligne (coupée si elle est trop longue). */
const legend = computed(() => {
  const items = legendItems.value.slice(0, 12).map((it) => ({ ...it, label: short(it.label, 18) }));
  const widths = items.map((it) => 18 + it.label.length * 6.2 + 12);
  let x = (W - widths.reduce((a, b) => a + b, 0)) / 2;
  return items.map((it, k) => {
    const item = { ...it, x: Math.max(4, x) };
    x += widths[k];
    return item;
  });
});
</script>

<template>
  <svg
    class="chart-svg"
    :viewBox="`0 0 ${W} ${H}`"
    role="img"
    :aria-label="chart.title ? `Graphique : ${chart.title}` : 'Graphique'"
    preserveAspectRatio="xMidYMid meet"
  >
    <text v-if="chart.title" class="title" :x="W / 2" y="22" text-anchor="middle">{{ short(chart.title, 70) }}</text>

    <template v-if="!isPie">
      <!-- Graduations de l'axe des valeurs et quadrillage. -->
      <g v-for="t in scale.ticks" :key="t" class="grid">
        <template v-if="horizontal">
          <line :x1="pos(t)" :x2="pos(t)" :y1="top" :y2="bottom" />
          <text :x="pos(t)" :y="bottom + 14" text-anchor="middle">{{ tickLabel(t) }}</text>
        </template>
        <template v-else>
          <line :x1="left" :x2="right" :y1="pos(t)" :y2="pos(t)" />
          <text :x="left - 6" :y="pos(t) + 4" text-anchor="end">{{ tickLabel(t) }}</text>
        </template>
      </g>
      <!-- Catégories. -->
      <template v-for="(c, j) in chart.categories" :key="`c${j}`">
        <text
          v-if="j % every === 0"
          class="cat"
          :x="horizontal ? left - 6 : band(j)[0] + band(j)[1] / 2"
          :y="horizontal ? band(j)[0] + band(j)[1] / 2 + 4 : bottom + 16"
          :text-anchor="horizontal ? 'end' : 'middle'"
        >
          {{ short(c, horizontal ? 15 : Math.max(4, Math.floor(band(j)[1] * every / 6.5))) }}
        </text>
      </template>

      <rect v-for="b in bars" :key="b.key" :x="b.x" :y="b.y" :width="Math.max(b.w, 0.5)" :height="Math.max(b.h, 0.5)" :fill="b.color">
        <title>{{ b.label }}</title>
      </rect>

      <g v-for="l in lines" :key="l.key">
        <polygon v-if="l.area" :points="l.area" :fill="l.color" fill-opacity="0.55" />
        <path :d="l.path" fill="none" :stroke="l.color" stroke-width="2.25" stroke-linejoin="round" />
        <circle v-for="(p, k) in l.points.length <= 40 ? l.points : []" :key="k" :cx="p[0]" :cy="p[1]" r="3" :fill="l.color" />
      </g>

      <!-- La ligne du zéro. -->
      <line
        class="axis"
        :x1="horizontal ? pos(0) : left"
        :x2="horizontal ? pos(0) : right"
        :y1="horizontal ? top : pos(0)"
        :y2="horizontal ? bottom : pos(0)"
      />
    </template>

    <path v-for="s in slices" :key="s.key" :d="s.d" :fill="s.color" class="slice">
      <title>{{ s.label }}</title>
    </path>

    <g v-for="it in legend" :key="it.label + it.x" class="legend">
      <rect :x="it.x" :y="H - 21" width="11" height="11" rx="2" :fill="it.color" />
      <text :x="it.x + 16" :y="H - 11">{{ it.label }}</text>
    </g>
  </svg>
</template>

<style scoped>
.chart-svg {
  display: block;
  width: 100%;
  height: 100%;
  font: 11px / 1 var(--din, sans-serif);
  fill: currentColor;
}

.title {
  font-size: 15px;
  font-weight: 600;
}

.grid line {
  stroke: currentColor;
  stroke-opacity: 0.15;
}

.grid text,
.cat,
.legend text {
  fill: currentColor;
  fill-opacity: 0.8;
}

.axis {
  stroke: currentColor;
  stroke-opacity: 0.5;
}

.slice {
  stroke: #ffffff;
  stroke-width: 1.5;
}
</style>
