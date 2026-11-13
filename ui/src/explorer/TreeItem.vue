<script setup lang="ts">
// Un dossier de l'arbre, et ses enfants s'il est déplié (récursif).
import { ref } from "vue";
import * as dnd from "./dnd";
import { icons } from "./icons";
import { toggle, type TreeNode } from "./tree";
import { size } from "./format";

const props = defineProps<{ node: TreeNode; current: string; depth: number }>();
const emit = defineEmits<{ go: [path: string]; drop: [dest: string, e: DragEvent]; openTab: [path: string] }>();

// L'arbre n'est pas virtuel (la liste l'est) : au-delà, un dossier comme WinSxS
// (33 000 sous-dossiers) ferait des milliers de lignes. La liste les montre.
const TREE_LIMIT = 500;

const target = ref(false);

function onOver(e: DragEvent) {
  if (dnd.over(e, props.node.path)) target.value = true;
}

function onDrop(e: DragEvent) {
  target.value = false;
  if (!dnd.ours(e)) return;
  e.preventDefault();
  emit("drop", props.node.path, e);
}

function onAux(e: MouseEvent) {
  if (e.button === 1) {
    e.preventDefault();
    emit("openTab", props.node.path);
  }
}

const active = () => props.current.toLowerCase().replace(/\\+$/, "") === props.node.path.toLowerCase().replace(/\\+$/, "");
</script>

<template>
  <li>
    <div
      class="row"
      :class="{ on: active(), target }"
      :style="{ paddingLeft: `${4 + depth * 14}px` }"
      :title="node.path"
      @dragover="onOver"
      @dragleave="target = false"
      @drop="onDrop"
      @auxclick="onAux"
      @mousedown.middle.prevent
    >
      <button class="chevron" :class="{ open: node.open }" :aria-label="node.open ? 'Replier' : 'Déplier'" @click="toggle(node)">
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 2.5 8 6l-3.5 3.5" /></svg>
      </button>
      <button class="name" @click="emit('go', node.path)">
        <img v-if="icons.get('dir')?.image" class="ico" :src="icons.get('dir')!.image!" alt="" />
        <span class="text">{{ node.name }}</span>
        <span v-if="node.free != null" class="free">{{ size(node.free) }} libres</span>
      </button>
    </div>
    <ul v-if="node.open && node.children?.length">
      <TreeItem
        v-for="child in node.children.slice(0, TREE_LIMIT)"
        :key="child.path"
        :node="child"
        :current="current"
        :depth="depth + 1"
        @go="(p) => emit('go', p)"
        @drop="(d, e) => emit('drop', d, e)"
        @open-tab="(p) => emit('openTab', p)"
      />
      <li v-if="node.children.length > TREE_LIMIT" class="more" :style="{ paddingLeft: `${22 + (depth + 1) * 14}px` }">
        et {{ (node.children.length - TREE_LIMIT).toLocaleString("fr-FR") }} autres : ouvrir le dossier pour les voir
      </li>
    </ul>
  </li>
</template>

<style scoped>
ul {
  list-style: none;
  margin: 0;
  padding: 0;
}

.row {
  display: flex;
  align-items: center;
  border-radius: 6px;
}

.row:hover {
  background: var(--row-active);
}

.row.on {
  background: var(--row-active);
  font-weight: 600;
}

.row.target {
  box-shadow: inset 0 0 0 2px var(--focus);
}

button {
  border: 0;
  background: transparent;
  cursor: pointer;
}

.chevron {
  flex: none;
  width: 18px;
  height: 24px;
  display: grid;
  place-items: center;
  padding: 0;
  color: var(--muted);
}

.chevron svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.6;
  transition: transform 0.12s;
}

.chevron.open svg {
  transform: rotate(90deg);
}

.name {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 3px 6px 3px 2px;
  text-align: left;
}

.ico {
  flex: none;
  width: 16px;
  height: 16px;
}

.text {
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.more {
  padding: 3px 6px;
  font-size: 11px;
  font-style: italic;
  color: var(--muted);
}

.free {
  flex: none;
  margin-left: auto;
  font-size: 11px;
  font-weight: 400;
  color: var(--muted);
}
</style>
