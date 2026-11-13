<script setup lang="ts">
// Le volet de gauche : dossier indexé, dossiers connus, lecteurs.
import type { Places, PlaceView } from "../api";
import { size } from "./format";

defineProps<{ places: Places | null; current: string }>();
const emit = defineEmits<{ go: [path: string] }>();

/** Le dossier affiché est-il celui-ci (ou dedans, pour les lecteurs) ? */
function active(place: PlaceView, current: string): boolean {
  return current.toLowerCase() === place.path.toLowerCase();
}

function usage(d: PlaceView): number | null {
  if (d.total == null || d.free == null || d.total === 0) return null;
  return (d.total - d.free) / d.total;
}
</script>

<template>
  <nav class="side" aria-label="Emplacements">
    <template v-if="places">
      <ul>
        <li v-for="p in places.places" :key="p.path">
          <button :class="{ on: active(p, current), indexed: p.kind === 'indexed' }" :title="p.path" @click="emit('go', p.path)">
            <span class="mark" :data-kind="p.kind" aria-hidden="true"></span>{{ p.name }}
          </button>
        </li>
      </ul>
      <h3>Lecteurs</h3>
      <ul>
        <li v-for="d in places.drives" :key="d.path">
          <button :class="{ on: active(d, current) }" :title="d.path" @click="emit('go', d.path)">
            <span class="mark" data-kind="drive" aria-hidden="true"></span>
            <span class="drive">
              <span>{{ d.name }}</span>
              <span v-if="usage(d) != null" class="meter"><span :style="{ width: `${usage(d)! * 100}%` }"></span></span>
              <span v-if="d.free != null" class="free">{{ size(d.free) }} libres</span>
            </span>
          </button>
        </li>
      </ul>
    </template>
  </nav>
</template>

<style scoped>
.side {
  width: 210px;
  flex: none;
  overflow-y: auto;
  border-right: 1px solid var(--line);
  background: var(--paper);
  padding: 10px 8px;
}

ul {
  list-style: none;
  margin: 0;
  padding: 0;
}

h3 {
  margin: 14px 10px 4px;
  font-size: var(--t-small);
  font-weight: 600;
  color: var(--muted);
}

button {
  width: 100%;
  display: flex;
  align-items: flex-start;
  gap: 9px;
  border: 0;
  border-radius: 6px;
  padding: 6px 10px;
  background: transparent;
  text-align: left;
  cursor: pointer;
}

button:hover {
  background: var(--row-active);
}

button.on {
  background: var(--row-active);
  font-weight: 600;
}

button.indexed {
  margin-bottom: 6px;
}

.mark {
  flex: none;
  width: 8px;
  height: 8px;
  margin-top: 6px;
  border-radius: 2px;
  background: var(--line);
}

.mark[data-kind="indexed"] {
  background: var(--amber);
  border-radius: 50%;
}

.mark[data-kind="drive"] {
  background: var(--muted);
  opacity: 0.5;
}

.drive {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
  flex: 1;
}

.meter {
  height: 4px;
  border-radius: 2px;
  background: var(--line);
  overflow: hidden;
}

.meter > span {
  display: block;
  height: 100%;
  background: var(--muted);
}

.free {
  font-size: 11px;
  color: var(--muted);
}

@media (max-width: 820px) {
  .side {
    width: 160px;
  }
}
</style>
