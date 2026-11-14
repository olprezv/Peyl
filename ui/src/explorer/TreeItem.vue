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

/** Lecteur : la part occupée (0 à 1), pour la jauge ; `null` si inconnue. */
const used = () => {
  const { free, total } = props.node;
  return total && free != null ? Math.min(1, Math.max(0, 1 - free / total)) : null;
};
</script>

<template>
  <li>
    <div
      class="row"
      :class="{ on: active(), target, drive: depth === 0 }"
      :style="{ paddingLeft: `${2 + depth * 14}px` }"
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
        <svg v-if="depth === 0" class="ico disk" viewBox="0 0 20 20" aria-hidden="true">
          <rect x="2.5" y="6" width="15" height="8" rx="1.5" />
          <path d="M5.5 11h4" />
          <circle cx="14" cy="11" r="0.6" />
        </svg>
        <img v-else-if="icons.get('dir')?.image" class="ico" :src="icons.get('dir')!.image!" alt="" />
        <span class="text-col">
          <span class="text">{{ node.name }}</span>
          <span v-if="depth === 0 && used() != null" class="gauge" :class="{ full: used()! > 0.9 }" aria-hidden="true">
            <span :style="{ width: `${used()! * 100}%` }"></span>
          </span>
          <span v-if="node.free != null" class="free">{{ size(node.free) }} libres sur {{ size(node.total ?? 0) }}</span>
        </span>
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
      <li v-if="node.children.length > TREE_LIMIT" class="more" :style="{ paddingLeft: `${20 + (depth + 1) * 14}px` }">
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
  min-height: 26px;
  border-radius: var(--r-row);
}

.row:hover {
  background: var(--hover);
}

.row.on {
  background: var(--sel);
  font-weight: 600;
}

.row.target {
  box-shadow: inset 0 0 0 2px var(--accent);
}

.row.drive {
  margin-top: 2px;
}

button {
  border: 0;
  background: transparent;
  cursor: pointer;
}

.chevron {
  flex: none;
  align-self: stretch;
  width: 18px;
  display: grid;
  place-items: center;
  padding: 0;
  color: var(--text-2);
}

.chevron svg {
  width: 9px;
  height: 9px;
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
  gap: 7px;
  padding: 3px 6px 3px 2px;
  text-align: left;
}

.drive .chevron {
  align-self: flex-start;
  height: 28px;
}

.drive .name {
  align-items: flex-start;
  padding: 5px 8px 6px 2px;
}

.ico {
  flex: none;
  width: 16px;
  height: 16px;
}

.disk {
  fill: none;
  stroke: var(--text-2);
  stroke-width: 1.4;
  stroke-linecap: round;
}

.text-col {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
}

.text {
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* La jauge d'un lecteur : la part occupée, rouge au-delà de 90 %. */
.gauge {
  display: block;
  height: 4px;
  margin: 4px 0 3px;
  border-radius: 2px;
  background: var(--rule);
  overflow: hidden;
}

.gauge > span {
  display: block;
  height: 100%;
  border-radius: 2px;
  background: var(--accent);
}

.gauge.full > span {
  background: var(--danger);
}

.free {
  font: 400 var(--t-xs) / 1.2 var(--din);
  color: var(--text-2);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.more {
  padding: 3px 6px;
  font-size: var(--t-xs);
  font-style: italic;
  color: var(--text-2);
}
</style>
