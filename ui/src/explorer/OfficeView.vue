<script setup lang="ts">
// L'aperçu Office maison (jalon 16) : un DOCX, un PPTX ou un XLSX lu par
// IndexFiles lui-même (sans Office), dessiné ici bloc par bloc. Tout le texte
// passe par l'interpolation de Vue, jamais par `v-html` : un document piégé ne
// peut rien injecter dans la page. Ce n'est pas la mise en page exacte de
// Word ou de PowerPoint, mais tout le contenu, lisible.
import { computed, ref, watch } from "vue";
import type { BlockView, DocumentView, RunView } from "../api";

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

/** `A`, `B`… `AA` : l'en-tête des colonnes d'une feuille. */
function columnName(i: number): string {
  let name = "";
  for (let n = i + 1; n > 0; n = Math.floor((n - 1) / 26)) name = String.fromCharCode(65 + ((n - 1) % 26)) + name;
  return name;
}

const runClass = (r: RunView) => ({ b: r.bold, i: r.italic, u: r.underline });
const headingTag = (b: Extract<BlockView, { type: "heading" }>) => `h${Math.min(6, b.level + 2)}`;
const isEmpty = computed(() => props.doc.sections.every((s) => !s.title && s.blocks.length === 0));
</script>

<template>
  <div class="office" :class="doc.kind">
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

    <section
      v-for="(s, si) in shownSections"
      :key="si"
      class="section"
      :aria-label="doc.kind === 'slides' ? `Diapositive ${si + 1}` : (s.title ?? undefined)"
    >
      <header v-if="doc.kind === 'slides'" class="slide-head">
        <span class="n">{{ si + 1 }}</span>
        <h3 v-if="s.title" class="slide-title">{{ s.title }}</h3>
      </header>

      <template v-for="(b, bi) in s.blocks" :key="bi">
        <component :is="headingTag(b)" v-if="b.type === 'heading'" class="heading" :data-level="b.level">
          <span v-for="(r, ri) in b.runs" :key="ri" :class="runClass(r)">{{ r.text }}</span>
        </component>
        <p
          v-else-if="b.type === 'paragraph'"
          class="para"
          :class="{ bullet: b.bullet !== null }"
          :style="b.bullet !== null ? { marginLeft: `${1.2 + b.bullet * 1.4}em` } : undefined"
        >
          <span v-for="(r, ri) in b.runs" :key="ri" :class="runClass(r)">{{ r.text }}</span>
        </p>
        <div v-else-if="b.type === 'table'" class="table-wrap">
          <table>
            <thead v-if="doc.kind === 'sheets'">
              <tr>
                <th class="corner"></th>
                <th v-for="(_, ci) in b.rows[0] ?? []" :key="ci">{{ columnName(ci) }}</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="(row, ri) in b.rows" :key="ri">
                <th v-if="doc.kind === 'sheets'" class="row-n">{{ ri + 1 }}</th>
                <td v-for="(cell, ci) in row" :key="ci">{{ cell }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <figure v-else-if="b.type === 'image'" class="figure">
          <img v-if="b.url" :src="b.url" alt="" decoding="async" loading="lazy" />
          <span v-else class="lost">image non affichable</span>
        </figure>
      </template>
    </section>

    <p v-if="doc.truncated || doc.skippedImages" class="note">
      <template v-if="doc.truncated">Document coupé pour l'aperçu (trop long). </template>
      <template v-if="doc.skippedImages">
        {{ doc.skippedImages }} image{{ doc.skippedImages > 1 ? "s" : "" }} non affichable{{ doc.skippedImages > 1 ? "s" : "" }}
        (dessins de Windows, ou trop grandes).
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

td,
th {
  border: 1px solid #d0d7de;
  padding: 4px 8px;
  vertical-align: top;
  white-space: pre-wrap;
  text-align: left;
}

/* Excel : une grille sur la page, en-têtes de lignes et de colonnes. */
.sheets .section {
  background: var(--surface);
  color: var(--text);
  padding: 14px 16px;
  border-radius: 4px;
}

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

.lost {
  font-size: 12px;
  color: #6b7280;
}

.note {
  max-width: 760px;
  margin: 16px auto 0;
  font-size: var(--t-small);
  color: var(--text-2);
  text-align: center;
}
</style>
