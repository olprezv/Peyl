<script setup lang="ts">
// Le volet d'aperçu : le cartouche de l'élément sous le curseur (comme le
// bloc-titre d'un dessin technique : nom, type, taille, date, longueur), puis
// son contenu (texte extrait, image). Jalon 13 : l'état d'index n'est plus
// qu'une case du cartouche.
import { computed } from "vue";
import type { EntryView, Preview } from "../api";
import { family } from "../api";
import { fullDate, indexLabel, kind, size, stamp } from "./format";
import { icons } from "./icons";

const props = defineProps<{ entry: EntryView | null; preview: Preview | null; count: number }>();

const units = computed(() => {
  const p = props.preview;
  if (!p?.units || p.unitCount === 0) return null;
  const n = p.unitCount;
  const names = { pages: "page", slides: "diapositive", paragraphs: "paragraphe", lines: "ligne" };
  const name = names[p.units];
  return `${n.toLocaleString("fr-FR")} ${name}${n > 1 ? "s" : ""}`;
});

/** L'aperçu reçu correspond-il encore à l'élément affiché ? */
const current = computed(() => (props.preview && props.entry && props.preview.path === props.entry.path ? props.preview : null));

/** Le type : le nom de Windows s'il est connu. */
const typeName = computed(() => {
  const e = props.entry;
  if (!e) return "";
  if (e.dir) return kind(e);
  return icons.get(e.icon)?.typeName ?? kind(e);
});

/** Deuxième case de la ligne du haut : la taille, ou le nombre d'éléments d'un dossier. */
const measure = computed(() => {
  const e = props.entry;
  if (!e) return null;
  if (!e.dir) return { label: "Taille", value: size(e.size) };
  const n = current.value?.children;
  return n == null ? { label: "Contenu", value: "…" } : { label: "Contenu", value: `${n.toLocaleString("fr-FR")} élément${n > 1 ? "s" : ""}` };
});

/** La case de la recherche n'apparaît que si elle dit quelque chose d'utile. */
const searchState = computed(() => {
  const e = props.entry;
  if (!e || e.index.state === "outside" || e.index.state === "inside") return null;
  return indexLabel(e.index.state, e.index.reason);
});
</script>

<template>
  <aside class="pane" aria-label="Aperçu">
    <template v-if="entry">
      <section class="cartouche" aria-label="Fiche">
        <h2 class="title" :title="entry.path">{{ entry.name }}</h2>
        <div class="cells">
          <div class="cell">
            <span class="k">Type</span>
            <span class="v">{{ typeName }}</span>
          </div>
          <div v-if="measure" class="cell">
            <span class="k">{{ measure.label }}</span>
            <span class="v">{{ measure.value }}</span>
          </div>
          <div class="cell" :class="{ wide: !units }" :title="fullDate(entry.modified)">
            <span class="k">Modifié</span>
            <span class="v">{{ stamp(entry.modified) }}</span>
          </div>
          <div v-if="units" class="cell">
            <span class="k">Longueur</span>
            <span class="v">{{ units }}</span>
          </div>
          <div v-if="searchState" class="cell wide" :data-state="entry.index.state">
            <span class="k">Recherche</span>
            <span class="v">{{ searchState }}</span>
          </div>
        </div>
      </section>

      <img v-if="current?.image" class="image" :src="current.image" :alt="entry.name" />
      <div v-else-if="current?.text" class="page">
        <pre class="text" :data-family="family(entry.ext)">{{ current.text }}<span v-if="current.truncated" class="more">…</span></pre>
      </div>
      <p v-if="current?.note" class="note">{{ current.note }}</p>
    </template>
    <div v-else class="nothing">
      <p v-if="count > 0" class="nothing-count">{{ count.toLocaleString("fr-FR") }} élément{{ count > 1 ? "s" : "" }}</p>
      <p class="note">Sélectionne un fichier pour voir sa fiche et le début de son contenu.</p>
    </div>
  </aside>
</template>

<style scoped>
.pane {
  width: 330px;
  flex: none;
  display: flex;
  flex-direction: column;
  gap: 14px;
  overflow-y: auto;
  border-left: 1px solid var(--rule);
  background: var(--surface);
  padding: 14px 14px 18px;
  user-select: text;
}

/* Le cartouche : cadre extérieur appuyé, filets intérieurs fins, petites
   légendes et valeurs en DIN, comme le bloc-titre d'un plan. */
.cartouche {
  flex: none;
  border: 1.5px solid var(--text-2);
  border-radius: 2px;
}

.title {
  margin: 0;
  padding: 10px 12px 11px;
  font: 600 var(--t-title) / 1.25 var(--din);
  font-stretch: 92%;
  letter-spacing: -0.005em;
  word-break: break-word;
  border-bottom: 1.5px solid var(--text-2);
}

.cells {
  display: grid;
  grid-template-columns: 1fr 1fr;
}

.cell {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 6px 10px 7px;
  border-top: 1px solid var(--rule-strong);
}

.cell:nth-child(-n + 2) {
  border-top: 0;
}

/* Filet vertical entre les deux colonnes (cases de gauche). */
.cell:nth-child(odd):not(.wide) {
  border-right: 1px solid var(--rule-strong);
}

.cell.wide {
  grid-column: 1 / -1;
}

.k {
  font: 400 var(--t-xs) / 1.2 var(--din);
  color: var(--text-2);
}

.v {
  font: 400 var(--t-body) / 1.3 var(--din);
  overflow-wrap: anywhere;
}

.cell[data-state="failed"] .v {
  color: var(--danger);
}

.cell[data-state="indexed"] .v::before {
  content: "";
  display: inline-block;
  width: 0.9em;
  height: 0.55em;
  margin-right: 6px;
  border-radius: 2px;
  background: var(--hl);
  vertical-align: 0.05em;
}

.image {
  display: block;
  max-width: 100%;
  max-height: 360px;
  align-self: flex-start;
  border-radius: 2px;
  border: 1px solid var(--rule);
  background: var(--field);
}

/* Le début du contenu, posé comme une page. */
.page {
  flex: none;
  padding: 12px 14px;
  border-radius: var(--r-field);
  background: var(--field);
}

.text {
  margin: 0;
  font: 14px / 1.55 var(--read);
  white-space: pre-wrap;
  word-break: break-word;
}

.text[data-family="code"] {
  font: 12px / 1.5 var(--code);
}

.more {
  color: var(--text-2);
}

.note {
  margin: 0;
  font-size: var(--t-small);
  color: var(--text-2);
}

.nothing {
  margin: auto 0;
  text-align: center;
  padding: 0 12px 40px;
}

.nothing-count {
  margin: 0 0 4px;
  font: 500 22px / 1.2 var(--din);
}

@media (max-width: 1000px) {
  .pane {
    width: 270px;
  }
}

/* Petite fenêtre : la liste passe avant l'aperçu (Alt+P le garde en mémoire). */
@media (max-width: 800px) {
  .pane {
    display: none;
  }
}
</style>
