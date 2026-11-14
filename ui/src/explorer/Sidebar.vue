<script setup lang="ts">
// Le volet de gauche : dossier indexé et dossiers connus, puis l'arbre des
// dossiers (jalon 11), avec les lecteurs comme racines.
import { ref } from "vue";
import type { Places, PlaceView } from "../api";
import * as dnd from "./dnd";
import { icons, want } from "./icons";
import TreeItem from "./TreeItem.vue";
import { roots } from "./tree";

defineProps<{ places: Places | null; current: string }>();
const emit = defineEmits<{ go: [path: string]; drop: [dest: string, e: DragEvent]; openTab: [path: string] }>();

want(["dir"]);

function active(place: PlaceView, current: string): boolean {
  return current.toLowerCase() === place.path.toLowerCase();
}

const target = ref<string | null>(null);

function onOver(e: DragEvent, path: string) {
  if (dnd.over(e, path)) target.value = path;
}

function onDrop(e: DragEvent, path: string) {
  target.value = null;
  if (!dnd.ours(e)) return;
  e.preventDefault();
  emit("drop", path, e);
}
</script>

<template>
  <nav class="side" aria-label="Emplacements">
    <template v-if="places">
      <h3>Accès rapide</h3>
      <ul class="places">
        <li v-for="p in places.places" :key="p.path">
          <button
            :class="{ on: active(p, current), target: target === p.path }"
            :title="p.kind === 'indexed' ? `${p.path}\nDossier indexé : son contenu est cherchable` : p.path"
            @click="emit('go', p.path)"
            @auxclick.prevent="$event.button === 1 && emit('openTab', p.path)"
            @dragover="onOver($event, p.path)"
            @dragleave="target = null"
            @drop="onDrop($event, p.path)"
          >
            <img v-if="icons.get('dir')?.image" class="ico" :src="icons.get('dir')!.image!" alt="" />
            <span class="name">{{ p.name }}</span>
            <svg v-if="p.kind === 'indexed'" class="indexed" viewBox="0 0 20 20" aria-label="indexé">
              <circle cx="8.5" cy="8.5" r="5" />
              <path d="m12.3 12.3 4 4" />
            </svg>
          </button>
        </li>
      </ul>
      <h3>Ce PC</h3>
      <ul class="tree">
        <TreeItem
          v-for="node in roots"
          :key="node.path"
          :node="node"
          :current="current"
          :depth="0"
          @go="(p) => emit('go', p)"
          @drop="(d, e) => emit('drop', d, e)"
          @open-tab="(p) => emit('openTab', p)"
        />
      </ul>
    </template>
  </nav>
</template>

<style scoped>
.side {
  width: 236px;
  flex: none;
  overflow: auto;
  border-right: 1px solid var(--rule);
  background: var(--rail);
  padding: 6px 6px 12px;
}

ul {
  list-style: none;
  margin: 0;
  padding: 0;
}

h3 {
  margin: 10px 10px 4px;
  font: 500 var(--t-small) / 1.3 var(--din);
  color: var(--text-2);
}

h3 + ul {
  margin-bottom: 6px;
}

.places button {
  width: 100%;
  height: 28px;
  display: flex;
  align-items: center;
  gap: 8px;
  border: 0;
  border-radius: var(--r-row);
  padding: 0 8px 0 10px;
  background: transparent;
  text-align: left;
  cursor: pointer;
}

.places button:hover {
  background: var(--hover);
}

.places button.on {
  background: var(--sel);
  font-weight: 600;
}

.places button.target {
  box-shadow: inset 0 0 0 2px var(--accent);
}

.name {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.ico {
  flex: none;
  width: 16px;
  height: 16px;
}

/* Le dossier indexé : une loupe discrète, pas une pastille. */
.indexed {
  flex: none;
  width: 13px;
  height: 13px;
  fill: none;
  stroke: var(--text-2);
  stroke-width: 1.8;
  stroke-linecap: round;
}

@media (max-width: 820px) {
  .side {
    width: 180px;
  }
}
</style>
