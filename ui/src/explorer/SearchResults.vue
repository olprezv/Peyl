<script setup lang="ts">
// Les résultats de la recherche de l'explorateur : d'abord les fichiers dont
// le nom contient les mots, puis les passages trouvés dans le contenu.
import { computed, nextTick, ref, watch } from "vue";
import type { ExplorerSearch, Hit, Snippet } from "../api";
import { family } from "../api";
import { icons, keyOfPath, want } from "./icons";

const props = defineProps<{
  response: ExplorerSearch | null;
  snippets: Map<number, Snippet>;
  cursor: number;
  pending: string | null;
}>();
const emit = defineEmits<{ pick: [index: number]; open: [index: number]; show: [index: number] }>();

const names = computed(() => props.response?.names ?? []);
const hits = computed(() => props.response?.hits ?? []);

watch([names, hits], ([n, h]) => want([...n, ...h].map((x) => keyOfPath(x.path))), { immediate: true });
const iconOf = (hit: Hit) => icons.get(keyOfPath(hit.path))?.image ?? null;

const root = ref<HTMLElement | null>(null);
watch(
  () => props.cursor,
  () =>
    void nextTick(() => {
      root.value?.querySelector(".item.cur")?.scrollIntoView({ block: "nearest" });
    }),
);

function where(hit: Hit): string {
  return [hit.folder, hit.location].filter((p): p is string => !!p).join(", ");
}

const summary = computed(() => {
  const r = props.response;
  if (!r) return "";
  if (r.error) return r.error;
  if (r.onlyStopwords) return "Seulement des mots trop courants : précise ta recherche.";
  const ms = (r.micros / 1000).toLocaleString("fr-FR", { maximumFractionDigits: 1 });
  const place = r.scope ? `dans ce dossier` : "dans tout l'index (ce dossier n'est pas indexé)";
  return `${r.total} document${r.total > 1 ? "s" : ""} par le contenu, ${r.namesTotal} par le nom, ${place}, en ${ms} ms`;
});

const corrections = computed(() =>
  (props.response?.corrections ?? [])
    .filter((c) => c.suggestions.length > 0)
    .map((c) => `${c.word} → ${c.suggestions.slice(0, 3).join(", ")}`),
);
</script>

<template>
  <div ref="root" class="results">
    <p class="summary">
      {{ summary }} <span v-if="pending" class="pending">({{ pending }})</span>
    </p>
    <p v-if="corrections.length" class="summary">Recherche approchée : {{ corrections.join(" ; ") }}</p>

    <template v-if="names.length">
      <h3>Par le nom<span v-if="response && response.namesTotal > names.length"> ({{ names.length }} premiers)</span></h3>
      <ol>
        <li
          v-for="(hit, i) in names"
          :key="`n${hit.doc}`"
          class="item"
          :class="{ cur: i === cursor }"
          :title="hit.path"
          @mousedown.left="emit('pick', i)"
          @dblclick="emit('open', i)"
        >
          <div class="head">
            <img v-if="iconOf(hit)" class="ico" :src="iconOf(hit)!" alt="" />
            <span class="tag" :data-family="family(hit.ext)">{{ hit.ext || "fichier" }}</span>
            <span class="name">{{ hit.name }}</span>
            <span class="where">{{ hit.folder }}</span>
          </div>
        </li>
      </ol>
    </template>

    <template v-if="hits.length">
      <h3>Dans le contenu<span v-if="response && response.total > hits.length"> ({{ hits.length }} meilleurs)</span></h3>
      <ol>
        <li
          v-for="(hit, i) in hits"
          :key="`c${hit.doc}`"
          class="item"
          :class="{ cur: names.length + i === cursor }"
          :title="hit.path"
          @mousedown.left="emit('pick', names.length + i)"
          @dblclick="emit('open', names.length + i)"
        >
          <div class="head">
            <img v-if="iconOf(hit)" class="ico" :src="iconOf(hit)!" alt="" />
            <span class="tag" :data-family="family(hit.ext)">{{ hit.ext || "fichier" }}</span>
            <span class="name">{{ hit.name }}</span>
            <span class="where">{{ where(hit) }}</span>
          </div>
          <p v-if="snippets.get(hit.doc)?.fragments.length" class="snippet" :data-family="family(hit.ext)">
            <span v-if="snippets.get(hit.doc)!.cutBefore" class="cut">…</span
            ><template v-for="(f, j) in snippets.get(hit.doc)!.fragments" :key="j"
              ><mark v-if="f.hl">{{ f.text }}</mark
              ><template v-else>{{ f.text }}</template></template
            ><span v-if="snippets.get(hit.doc)!.cutAfter" class="cut">…</span>
          </p>
          <p v-else-if="snippets.get(hit.doc)?.note" class="note">{{ snippets.get(hit.doc)!.note }}</p>
        </li>
      </ol>
    </template>

    <p v-if="response && !response.error && !names.length && !hits.length && !response.onlyStopwords" class="empty">
      Rien trouvé, ni dans les noms ni dans le contenu.
    </p>
  </div>
</template>

<style scoped>
.results {
  flex: 1;
  min-width: 0;
  overflow-y: auto;
  padding: 6px 8px 12px;
}

.summary {
  margin: 6px 10px;
  font-size: var(--t-small);
  color: var(--muted);
}

.pending {
  font-style: italic;
}

h3 {
  margin: 14px 10px 4px;
  font-size: var(--t-small);
  font-weight: 600;
  color: var(--muted);
}

ol {
  list-style: none;
  margin: 0;
  padding: 0;
}

.item {
  position: relative;
  padding: 7px 12px;
  border-radius: 6px;
  cursor: default;
}

.item.cur {
  background: var(--row-active);
  box-shadow: inset 3px 0 0 var(--amber);
}

.head {
  display: flex;
  align-items: baseline;
  gap: 10px;
  min-width: 0;
}

.ico {
  flex: none;
  width: 18px;
  height: 18px;
  align-self: center;
}

.tag {
  flex: none;
  min-width: 34px;
  text-align: center;
  font: 600 11px / 18px var(--ui);
  padding: 0 6px;
  border-radius: 4px;
  color: var(--muted);
  background: var(--paper);
  border: 1px solid var(--line);
}

.tag[data-family="pdf"] {
  color: #b4372f;
}

.tag[data-family="office"] {
  color: #2f62b4;
}

.tag[data-family="code"] {
  color: #2f8a57;
}

.name {
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.where {
  margin-left: auto;
  flex: none;
  max-width: 45%;
  font-size: var(--t-small);
  color: var(--muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  direction: rtl;
  text-align: right;
}

.snippet {
  margin: 4px 0 0 44px;
  font: var(--t-read) / 1.5 var(--read);
  max-width: 80ch;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  user-select: text;
}

.snippet[data-family="code"] {
  font: 13px / 1.55 var(--code);
}

.cut {
  color: var(--muted);
}

.note,
.empty {
  margin: 4px 0 0 44px;
  font-size: var(--t-small);
  font-style: italic;
  color: var(--muted);
}

.empty {
  margin: 16px 10px;
}

@media (prefers-color-scheme: dark) {
  .tag[data-family="pdf"] {
    color: #f08a80;
  }

  .tag[data-family="office"] {
    color: #8fb0ff;
  }

  .tag[data-family="code"] {
    color: #7fd3a1;
  }
}
</style>
