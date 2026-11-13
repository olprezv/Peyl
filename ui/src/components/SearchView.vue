<script setup lang="ts">
import { computed, nextTick, reactive, ref, watch } from "vue";
import { api, atOf, family, openExplorer, type Hit, type SearchResponse, type Snippet, type Status } from "../api";

const props = defineProps<{ status: Status | null }>();
const emit = defineEmits<{ settings: [] }>();

const query = ref("");
const input = ref<HTMLInputElement | null>(null);
const list = ref<HTMLElement | null>(null);
const response = ref<SearchResponse | null>(null);
/** Erreur de la dernière frappe (requête incomplète…) : les résultats
 * précédents restent affichés. */
const pending = ref<string | null>(null);
const selected = ref(0);
const snippets = reactive(new Map<number, Snippet>());
const actionError = ref<string | null>(null);

/** Numéro de la dernière requête envoyée : une réponse plus ancienne est
 * ignorée (elle arriverait après celle qu'on attend). */
let seq = 0;

const SNIPPET_BATCH = 8;

async function run(text: string) {
  const mine = ++seq;
  actionError.value = null;
  if (!text.trim()) {
    response.value = null;
    pending.value = null;
    snippets.clear();
    return;
  }
  const r = await api.search(mine, text);
  if (mine !== seq) return;
  if (r.error && response.value && response.value.hits.length > 0) {
    pending.value = r.error;
    return;
  }
  pending.value = null;
  response.value = r;
  selected.value = 0;
  snippets.clear();
  list.value?.scrollTo({ top: 0 });
  // Extraits par petits lots, les premiers résultats d'abord : relire un
  // gros PDF ne retarde pas l'affichage de la liste.
  const docs = r.hits.map((h) => h.doc);
  for (let i = 0; i < docs.length; i += SNIPPET_BATCH) {
    const batch = await api.snippets(mine, docs.slice(i, i + SNIPPET_BATCH));
    if (mine !== seq) return;
    for (const s of batch) snippets.set(s.doc, s);
  }
}

watch(query, (text) => void run(text));

const hits = computed(() => response.value?.hits ?? []);
const current = computed<Hit | undefined>(() => hits.value[selected.value]);

function where(hit: Hit): string {
  const parts = [hit.folder, hit.location].filter((p): p is string => !!p);
  return parts.join(", ");
}

function move(delta: number) {
  if (hits.value.length === 0) return;
  selected.value = Math.max(0, Math.min(hits.value.length - 1, selected.value + delta));
  void nextTick(() => {
    list.value?.querySelector(".hit.active")?.scrollIntoView({ block: "nearest" });
  });
}

async function open(hit: Hit | undefined, reveal: boolean) {
  if (!hit) return;
  try {
    await api.open(hit.path, reveal, reveal ? null : atOf(hit));
    actionError.value = null;
  } catch (e) {
    actionError.value = String(e);
  }
}

function onKey(e: KeyboardEvent) {
  switch (e.key) {
    case "ArrowDown":
      e.preventDefault();
      move(1);
      break;
    case "ArrowUp":
      e.preventDefault();
      move(-1);
      break;
    case "PageDown":
      e.preventDefault();
      move(6);
      break;
    case "PageUp":
      e.preventDefault();
      move(-6);
      break;
    case "Enter":
      e.preventDefault();
      void open(current.value, e.ctrlKey);
      break;
    case "Escape":
      e.preventDefault();
      if (query.value) query.value = "";
      else void api.hide();
      break;
    case "e":
    case "E":
      // Jalon 10 : ouvrir l'explorateur sur ce fichier (ou sur le dossier indexé).
      if (e.ctrlKey) {
        e.preventDefault();
        void openExplorer(current.value?.path ?? null).catch((err) => (actionError.value = String(err)));
      }
      break;
  }
}

const summary = computed(() => {
  const r = response.value;
  if (!r) return null;
  if (r.error) return r.error;
  if (r.onlyStopwords) return "Seulement des mots trop courants : précise ta recherche.";
  if (r.total === 0) return "Aucun document ne contient ces mots.";
  const ms = (r.micros / 1000).toLocaleString("fr-FR", { maximumFractionDigits: 1 });
  const shown = r.total > r.hits.length ? `, ${r.hits.length} affichés` : "";
  return `${r.total} résultat${r.total > 1 ? "s" : ""} en ${ms} ms${shown}`;
});

const corrections = computed(() =>
  (response.value?.corrections ?? [])
    .filter((c) => c.suggestions.length > 0)
    .map((c) => `${c.word} → ${c.suggestions.slice(0, 3).join(", ")}`),
);

const noIndex = computed(() => props.status?.phase === "noFolder");

/** Appelée quand la fenêtre s'ouvre : le texte est sélectionné, prêt à être
 * remplacé, comme dans Spotlight. */
function focus() {
  input.value?.focus();
  input.value?.select();
}

defineExpose({ focus });
</script>

<template>
  <section class="search">
    <header class="bar">
      <svg class="lens" viewBox="0 0 24 24" aria-hidden="true">
        <circle cx="10.5" cy="10.5" r="6.5" />
        <line x1="15.5" y1="15.5" x2="20.5" y2="20.5" />
      </svg>
      <input
        ref="input"
        v-model="query"
        class="query"
        type="text"
        spellcheck="false"
        autocomplete="off"
        placeholder="Rechercher dans tes cours"
        aria-label="Recherche"
        :disabled="noIndex"
        @keydown="onKey"
      />
      <button class="icon" title="Réglages (Ctrl+,)" aria-label="Réglages" @click="emit('settings')">
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="12" cy="12" r="3.2" />
          <path
            d="M12 2.8v2.6M12 18.6v2.6M21.2 12h-2.6M5.4 12H2.8M18.5 5.5l-1.8 1.8M7.3 16.7l-1.8 1.8M18.5 18.5l-1.8-1.8M7.3 7.3 5.5 5.5"
          />
        </svg>
      </button>
    </header>

    <div ref="list" class="body">
      <div v-if="noIndex" class="empty">
        <p>Aucun dossier n'est indexé pour l'instant.</p>
        <button class="primary" @click="emit('settings')">Choisir un dossier</button>
      </div>

      <div v-else-if="!response" class="help">
        <p class="lead">Tape quelques mots : les passages de tes cours qui les contiennent apparaissent ici.</p>
        <dl>
          <dt><code>transformée fourier</code></dt>
          <dd>les documents qui contiennent les deux mots, sous toutes leurs formes</dd>
          <dt><code>"théorème de Pythagore"</code></dt>
          <dd>la phrase exacte</dd>
          <dt><code>intégrale -brouillon</code></dt>
          <dd>sans les documents qui contiennent « brouillon »</dd>
          <dt><code>nyquist OR shannon</code></dt>
          <dd>l'un ou l'autre</dd>
          <dt><code>fourrier</code>, <code>fourier~</code></dt>
          <dd>les fautes de frappe sont tolérées ; <code>~</code> force la recherche approchée</dd>
          <dt><code>type:pdf</code>, <code>type:office</code></dt>
          <dd>seulement ces formats ; <code>-type:md</code> pour les exclure</dd>
          <dt><code>modifié:2025-09</code>, <code>modifié:7j</code></dt>
          <dd>modifiés ce mois-là, ou ces sept derniers jours ; aussi <code>&gt;2025</code>, <code>2025-01..2025-06</code></dd>
        </dl>
      </div>

      <template v-else>
        <p class="summary">
          {{ summary }}
          <span v-if="pending" class="pending">({{ pending }})</span>
        </p>
        <p v-if="corrections.length" class="corrections">Recherche approchée : {{ corrections.join(" ; ") }}</p>
        <ol class="hits">
          <li
            v-for="(hit, i) in hits"
            :key="hit.doc"
            class="hit"
            :class="{ active: i === selected }"
            :title="hit.path"
            @click="selected = i"
            @dblclick="open(hit, false)"
          >
            <div class="head">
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
    </div>

    <p v-if="actionError" class="action-error" role="alert">{{ actionError }}</p>
  </section>
</template>

<style scoped>
.search {
  display: flex;
  flex-direction: column;
  min-height: 0;
  flex: 1;
}

.bar {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 14px 14px 14px 20px;
  border-bottom: 1px solid var(--line);
}

.lens {
  width: 22px;
  height: 22px;
  flex: none;
  fill: none;
  stroke: var(--amber);
  stroke-width: 2.4;
  stroke-linecap: round;
}

.query {
  flex: 1;
  min-width: 0;
  border: 0;
  background: transparent;
  font: 400 var(--t-query) / 1.3 var(--ui-display);
  letter-spacing: -0.01em;
  outline: none;
  user-select: text;
}

.query::placeholder {
  color: var(--muted);
}

.icon {
  width: 34px;
  height: 34px;
  display: grid;
  place-items: center;
  border: 0;
  border-radius: 8px;
  background: transparent;
  cursor: pointer;
  color: var(--muted);
}

.icon:hover {
  background: var(--row-active);
  color: var(--graphite);
}

.icon svg {
  width: 19px;
  height: 19px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.7;
  stroke-linecap: round;
}

.body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 6px 0 10px;
}

.summary,
.corrections {
  margin: 6px 20px 4px;
  font-size: var(--t-small);
  color: var(--muted);
}

.pending {
  font-style: italic;
}

.hits {
  list-style: none;
  margin: 0;
  padding: 0;
}

.hit {
  position: relative;
  padding: 9px 20px 10px;
  cursor: default;
}

.hit.active {
  background: var(--row-active);
}

.hit.active::before {
  content: "";
  position: absolute;
  left: 0;
  top: 8px;
  bottom: 8px;
  width: 3px;
  border-radius: 0 3px 3px 0;
  background: var(--amber);
}

.head {
  display: flex;
  align-items: baseline;
  gap: 10px;
  min-width: 0;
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
  color: var(--graphite);
  max-width: 72ch;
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

.note {
  margin: 4px 0 0 44px;
  font-size: var(--t-small);
  font-style: italic;
  color: var(--muted);
}

.help,
.empty {
  padding: 18px 20px;
  max-width: 64ch;
}

.lead {
  margin: 0 0 14px;
  font: var(--t-read) / 1.5 var(--read);
}

.help dl {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 8px 18px;
  margin: 0;
}

.help dt {
  white-space: nowrap;
}

.help dd {
  margin: 0;
  color: var(--muted);
}

code {
  font: 13px var(--code);
  color: var(--graphite);
}

.primary {
  border: 0;
  border-radius: 8px;
  padding: 8px 14px;
  background: var(--ink);
  color: #fff;
  font-weight: 600;
  cursor: pointer;
}

@media (prefers-color-scheme: dark) {
  .primary {
    background: var(--amber);
    color: var(--ink);
  }
}

.action-error {
  margin: 0;
  padding: 8px 20px;
  font-size: var(--t-small);
  color: var(--danger);
  border-top: 1px solid var(--line);
}
</style>
