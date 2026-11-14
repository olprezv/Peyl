<script setup lang="ts">
// Les copies et déplacements en cours, en file ou finis (jalon 11).
import type { TransferView } from "../api";
import { size } from "./format";

defineProps<{ transfers: TransferView[] }>();
const emit = defineEmits<{ cancel: [id: number]; dismiss: [id: number] }>();

function name(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

function title(t: TransferView): string {
  const what = `${t.items} élément${t.items > 1 ? "s" : ""}`;
  const verb = t.mode === "copy" ? "Copie" : "Déplacement";
  const into = `vers « ${name(t.dest)} »`;
  switch (t.state) {
    case "queued":
      return `${verb} de ${what} ${into} : en attente`;
    case "running":
      return `${verb} de ${what} ${into}`;
    case "done":
      if (t.cancelled) return `${verb} interrompu : ce qui était fini reste en place`;
      if (t.unchanged === t.items) return `Déjà dans « ${name(t.dest)} » : rien à déplacer`;
      if (t.failures.length) return `${verb} fini, ${t.failures.length} problème${t.failures.length > 1 ? "s" : ""}`;
      return `${verb} fini : ${what} ${into}`;
  }
}

function percent(t: TransferView): number {
  if (t.state === "done") return 100;
  return t.totalBytes > 0 ? Math.min(100, (t.doneBytes / t.totalBytes) * 100) : 0;
}
</script>

<template>
  <section v-if="transfers.length" class="panel" aria-label="Transferts" aria-live="polite">
    <article v-for="t in transfers" :key="t.id" class="transfer" :data-state="t.state" :class="{ bad: t.failures.length > 0 }">
      <div class="line">
        <span class="title" :title="t.dest">{{ title(t) }}</span>
        <span v-if="t.state !== 'done' && t.totalBytes" class="amount">
          {{ size(t.doneBytes) }} sur {{ size(t.totalBytes) }}
        </span>
        <button v-if="t.state !== 'done'" class="link" @click="emit('cancel', t.id)">Annuler</button>
        <button v-else class="link" aria-label="Fermer" @click="emit('dismiss', t.id)">Fermer</button>
      </div>
      <div class="bar" aria-hidden="true"><span :style="{ width: `${percent(t)}%` }"></span></div>
      <p v-if="t.current && t.state === 'running'" class="current" :title="t.current">{{ name(t.current) }}</p>
      <ul v-if="t.failures.length" class="failures">
        <li v-for="f in t.failures.slice(0, 5)" :key="f.path" :title="f.path">
          <strong>{{ name(f.path) }}</strong> : {{ f.reason }}
        </li>
        <li v-if="t.failures.length > 5">et {{ t.failures.length - 5 }} autre(s)</li>
      </ul>
      <p v-if="t.linksSkipped" class="current">
        {{ t.linksSkipped }} lien{{ t.linksSkipped > 1 ? "s" : "" }} vers un dossier non suivi{{ t.linksSkipped > 1 ? "s" : "" }}
      </p>
    </article>
  </section>
</template>

<style scoped>
.panel {
  border-top: 1px solid var(--rule);
  max-height: 34%;
  overflow-y: auto;
  padding: 6px 14px;
  background: var(--surface);
}

.transfer + .transfer {
  margin-top: 8px;
}

.line {
  display: flex;
  align-items: baseline;
  gap: 12px;
  font-size: var(--t-small);
}

.title {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.amount {
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.link {
  border: 0;
  background: transparent;
  color: var(--accent);
  cursor: pointer;
  padding: 0;
  font-size: var(--t-small);
}

.bar {
  height: 4px;
  margin-top: 4px;
  border-radius: 2px;
  background: var(--rule);
  overflow: hidden;
}

.bar > span {
  display: block;
  height: 100%;
  background: var(--accent);
  transition: width 0.15s linear;
}

.transfer[data-state="queued"] .bar > span {
  background: transparent;
}

.bad .bar > span {
  background: var(--danger);
}

.current {
  margin: 3px 0 0;
  font-size: 11px;
  color: var(--text-2);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.failures {
  margin: 4px 0 0;
  padding-left: 16px;
  font-size: 11px;
  color: var(--danger);
}
</style>
