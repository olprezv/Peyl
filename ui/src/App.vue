<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from "vue";
import { api, onSearchText, onShown, onStatus, web, type Status } from "./api";
import SearchView from "./components/SearchView.vue";
import SettingsView from "./components/SettingsView.vue";

const view = ref<"search" | "settings">("search");
const status = ref<Status | null>(null);
const search = ref<InstanceType<typeof SearchView> | null>(null);

const unlisten: Array<() => void> = [];
let poll: number | undefined;

async function refresh() {
  try {
    status.value = await api.status();
  } catch {
    // L'application s'arrête : rien à afficher.
  }
}

function show(next: string) {
  view.value = next === "settings" ? "settings" : "search";
  void refresh();
  if (view.value === "search") void nextTick(() => search.value?.focus());
}

function onKey(e: KeyboardEvent) {
  if (e.ctrlKey && e.key === ",") {
    e.preventDefault();
    show("settings");
  }
}

onMounted(async () => {
  unlisten.push(await onStatus((s) => (status.value = s)));
  unlisten.push(await onShown(show));
  // Jalon 16 : une recherche venue de Norl (`--search`), pendant ou avant le lancement.
  const searchFor = (text: string) => {
    view.value = "search";
    void nextTick(() => search.value?.setQuery(text));
  };
  unlisten.push(
    await onSearchText((text) => {
      searchFor(text);
      // Reçue : on vide celle qui attendait (sinon un rechargement la relancerait).
      void web.takeSearch();
    }),
  );
  void web.takeSearch().then((text) => text && searchFor(text));
  window.addEventListener("keydown", onKey);
  // Pendant une première indexation, le nombre de documents grandit sans
  // événement : on le relit de temps en temps.
  poll = window.setInterval(() => {
    if (status.value?.phase === "indexing") void refresh();
  }, 1500);
  await refresh();
  void nextTick(() => search.value?.focus());
});

onUnmounted(() => {
  unlisten.forEach((f) => f());
  window.removeEventListener("keydown", onKey);
  window.clearInterval(poll);
});

const docs = computed(() => {
  const n = status.value?.docs ?? 0;
  return `${n.toLocaleString("fr-FR")} document${n > 1 ? "s" : ""}`;
});

/** La barre d'état : une phrase, pas des étiquettes. */
const line = computed(() => {
  const s = status.value;
  if (!s) return "";
  switch (s.phase) {
    case "noFolder":
      return "Aucun dossier indexé.";
    case "indexing":
      return `Indexation en cours, ${docs.value} pour l'instant.`;
    case "watching":
      return `${docs.value}, à jour.`;
    case "readOnly":
      return `${docs.value}, en lecture seule : ${s.message ?? ""}`;
    case "error":
      return s.message ?? "Erreur.";
  }
  return "";
});
</script>

<template>
  <main class="window">
    <SearchView v-if="view === 'search'" ref="search" :status="status" @settings="show('settings')" />
    <SettingsView v-else :status="status" @back="show('search')" />

    <footer class="status" :data-phase="status?.phase">
      <span class="line" :title="status?.message ?? undefined">
        <span v-if="status?.phase === 'indexing'" class="pulse" aria-hidden="true"></span>{{ line }}
      </span>
      <span v-if="view === 'search'" class="keys">
        <kbd>Entrée</kbd> ouvrir <kbd>Ctrl</kbd> <kbd>Entrée</kbd> dossier <kbd>Ctrl</kbd> <kbd>E</kbd> explorateur
        <kbd>Échap</kbd> fermer
      </span>
    </footer>
  </main>
</template>

<style scoped>
.window {
  height: 100%;
  display: flex;
  flex-direction: column;
  border: 1px solid var(--rule);
}

.status {
  display: flex;
  align-items: center;
  gap: 16px;
  padding: 8px 20px;
  border-top: 1px solid var(--rule);
  background: var(--rail);
  font-size: var(--t-small);
  color: var(--text-2);
}

.status[data-phase="error"] .line {
  color: var(--danger);
}

.line {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.keys {
  flex: none;
  display: flex;
  align-items: center;
  gap: 5px;
}

.keys kbd + kbd {
  margin-left: -1px;
}

.keys kbd:not(:first-child) {
  margin-left: 8px;
}

.keys kbd + kbd:not(:first-child) {
  margin-left: 0;
}

/* Seule animation : un point qui respire pendant l'indexation. */
.pulse {
  display: inline-block;
  width: 7px;
  height: 7px;
  margin-right: 8px;
  border-radius: 50%;
  background: var(--accent);
  vertical-align: 1px;
  animation: breathe 1.6s ease-in-out infinite;
}

@keyframes breathe {
  50% {
    opacity: 0.25;
  }
}

@media (max-width: 600px) {
  .keys {
    display: none;
  }
}
</style>
