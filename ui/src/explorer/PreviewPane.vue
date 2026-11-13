<script setup lang="ts">
// Le volet d'aperçu : informations sur l'élément sous le curseur, et son
// contenu (texte extrait, image).
import { computed } from "vue";
import type { EntryView, Preview } from "../api";
import { family } from "../api";
import { fullDate, indexLabel, kind, size } from "./format";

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
</script>

<template>
  <aside class="pane" aria-label="Aperçu">
    <template v-if="entry">
      <h2 :title="entry.name">{{ entry.name }}</h2>
      <dl>
        <dt>Type</dt>
        <dd>{{ kind(entry) }}</dd>
        <template v-if="!entry.dir">
          <dt>Taille</dt>
          <dd>{{ size(entry.size) }}</dd>
        </template>
        <template v-if="current?.children != null">
          <dt>Contenu</dt>
          <dd>{{ current.children.toLocaleString("fr-FR") }} élément{{ current.children > 1 ? "s" : "" }}</dd>
        </template>
        <template v-if="units">
          <dt>Longueur</dt>
          <dd>{{ units }}</dd>
        </template>
        <dt>Modifié</dt>
        <dd>{{ fullDate(entry.modified) }}</dd>
        <dt>Index</dt>
        <dd :data-state="entry.index.state">{{ indexLabel(entry.index.state, entry.index.reason) }}</dd>
      </dl>
      <img v-if="current?.image" class="image" :src="current.image" :alt="entry.name" />
      <pre v-else-if="current?.text" class="text" :data-family="family(entry.ext)">{{ current.text }}<span v-if="current.truncated" class="more">…</span></pre>
      <p v-if="current?.note" class="note">{{ current.note }}</p>
    </template>
    <p v-else class="note">{{ count.toLocaleString("fr-FR") }} élément{{ count > 1 ? "s" : "" }}. Sélectionne un fichier pour voir son aperçu.</p>
  </aside>
</template>

<style scoped>
.pane {
  width: 320px;
  flex: none;
  overflow-y: auto;
  border-left: 1px solid var(--line);
  padding: 14px 16px;
  user-select: text;
}

h2 {
  margin: 0 0 10px;
  font: 600 15px / 1.35 var(--ui-display);
  word-break: break-word;
}

dl {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 4px 12px;
  margin: 0 0 14px;
  font-size: var(--t-small);
}

dt {
  color: var(--muted);
}

dd {
  margin: 0;
  word-break: break-word;
}

dd[data-state="indexed"] {
  color: var(--amber);
  font-weight: 600;
}

dd[data-state="failed"] {
  color: var(--danger);
}

.image {
  display: block;
  max-width: 100%;
  max-height: 340px;
  border-radius: 6px;
  border: 1px solid var(--line);
  background: var(--paper);
}

.text {
  margin: 0;
  padding: 10px 12px;
  border-radius: 6px;
  background: var(--paper);
  border: 1px solid var(--line);
  font: 13px / 1.5 var(--read);
  white-space: pre-wrap;
  word-break: break-word;
}

.text[data-family="code"] {
  font: 12px / 1.5 var(--code);
}

.more {
  color: var(--muted);
}

.note {
  font-size: var(--t-small);
  font-style: italic;
  color: var(--muted);
}

@media (max-width: 1000px) {
  .pane {
    width: 260px;
  }
}
</style>
