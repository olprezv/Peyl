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
      <ul class="places">
        <li v-for="p in places.places" :key="p.path">
          <button
            :class="{ on: active(p, current), indexed: p.kind === 'indexed', target: target === p.path }"
            :title="p.path"
            @click="emit('go', p.path)"
            @auxclick.prevent="$event.button === 1 && emit('openTab', p.path)"
            @dragover="onOver($event, p.path)"
            @dragleave="target = null"
            @drop="onDrop($event, p.path)"
          >
            <span v-if="p.kind === 'indexed'" class="mark" aria-hidden="true"></span>
            <img v-else-if="icons.get('dir')?.image" class="ico" :src="icons.get('dir')!.image!" alt="" />
            {{ p.name }}
          </button>
        </li>
      </ul>
      <h3>Dossiers</h3>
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
  width: 230px;
  flex: none;
  overflow: auto;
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

.places button {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 9px;
  border: 0;
  border-radius: 6px;
  padding: 5px 10px;
  background: transparent;
  text-align: left;
  cursor: pointer;
}

.places button:hover,
.places button.on {
  background: var(--row-active);
}

.places button.on {
  font-weight: 600;
}

.places button.target {
  box-shadow: inset 0 0 0 2px var(--focus);
}

.places button.indexed {
  margin-bottom: 6px;
}

.mark {
  flex: none;
  width: 9px;
  height: 9px;
  margin: 0 3px;
  border-radius: 50%;
  background: var(--amber);
}

.ico {
  flex: none;
  width: 16px;
  height: 16px;
}

@media (max-width: 820px) {
  .side {
    width: 170px;
  }
}
</style>
