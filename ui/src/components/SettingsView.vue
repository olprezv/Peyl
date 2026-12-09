<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { api, media, type Settings, type SettingsView, type Status } from "../api";

defineProps<{ status: Status | null }>();
const emit = defineEmits<{ back: [] }>();

const view = ref<SettingsView | null>(null);
const draft = ref<Settings | null>(null);
const excludes = ref("");
const error = ref<string | null>(null);
const saved = ref(false);
const confirming = ref(false);

/** Copie de travail, clonée depuis la réponse brute. `structuredClone` refuse
 * un proxy de Vue (le contenu d'un `ref`) : cloner `view.value.settings`
 * échouait (DataCloneError), et le formulaire restait vide. */
function apply(fresh: SettingsView) {
  view.value = fresh;
  draft.value = structuredClone(fresh.settings);
  excludes.value = fresh.settings.excludes.join("\n");
}

async function load() {
  try {
    apply(await api.getSettings());
  } catch (e) {
    error.value = `réglages illisibles : ${String(e)}`;
  }
}

onMounted(load);

// Jalon 15 : le cache des vignettes sur le disque.
const cache = ref<[number, number] | null>(null);
const clearing = ref(false);
onMounted(async () => {
  try {
    cache.value = await media.cacheInfo();
  } catch {
    cache.value = null;
  }
});
async function clearCache() {
  clearing.value = true;
  try {
    cache.value = await media.cacheClear();
  } catch (e) {
    error.value = String(e);
  } finally {
    clearing.value = false;
  }
}
const cacheText = computed(() => {
  if (!cache.value) return "";
  const [n, bytes] = cache.value;
  if (!n) return "Aucune vignette gardée sur le disque.";
  const mo = bytes / (1 << 20);
  return `${n} vignette${n > 1 ? "s" : ""} gardée${n > 1 ? "s" : ""} sur le disque (${mo < 10 ? mo.toFixed(1) : Math.round(mo)} Mo sur 256).`;
});

/** Une autre option OCR reconstruit l'index (jalon 18 : un dossier ajouté ou
 * retiré, non). */
const rebuilds = computed(() => {
  const before = view.value?.settings;
  const after = draft.value;
  if (!before || !after) return false;
  return before.roots.length > 0 && before.ocr !== after.ocr;
});

/** Les dossiers retirés : leurs documents quittent l'index. */
const removed = computed(() => {
  const before = view.value?.settings;
  const after = draft.value;
  if (!before || !after) return [];
  return before.roots.filter((r) => !after.roots.includes(r));
});

const needsConfirm = computed(() => rebuilds.value || removed.value.length > 0);

/** Dossier à ajouter, tapé à la main. */
const typed = ref("");

function addRoot(folder: string) {
  const path = folder.trim();
  if (!path || !draft.value) return;
  const key = path.toLowerCase();
  if (!draft.value.roots.some((r) => r.toLowerCase() === key)) draft.value.roots.push(path);
  typed.value = "";
}

function removeRoot(i: number) {
  draft.value?.roots.splice(i, 1);
}

async function choose() {
  const folder = await api.pickFolder();
  if (folder) addRoot(folder);
}

// Jalon 18 : déplacer l'index (sur un autre disque, par exemple).
const moveTarget = ref<string | null>(null);
const moving = ref(false);

async function chooseIndexDir() {
  const folder = await api.pickFolder();
  if (folder) moveTarget.value = folder;
}

async function moveIndex() {
  if (!moveTarget.value) return;
  moving.value = true;
  error.value = null;
  saved.value = false;
  try {
    apply(await api.moveIndex(moveTarget.value));
    moveTarget.value = null;
  } catch (e) {
    error.value = String(e);
  } finally {
    moving.value = false;
  }
}

async function save(confirmed = false) {
  if (!draft.value) return;
  if (typed.value.trim()) addRoot(typed.value);
  if (needsConfirm.value && !confirmed) {
    confirming.value = true;
    return;
  }
  confirming.value = false;
  error.value = null;
  saved.value = false;
  const settings: Settings = {
    ...draft.value,
    excludes: excludes.value
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l.length > 0),
  };
  try {
    apply(await api.saveSettings(settings));
    saved.value = true;
  } catch (e) {
    error.value = String(e);
  }
}

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.preventDefault();
    if (confirming.value) confirming.value = false;
    else emit("back");
  }
}
</script>

<template>
  <section class="settings" @keydown="onKey">
    <header class="bar">
      <button class="back" @click="emit('back')">Retour à la recherche</button>
      <h1>Réglages</h1>
    </header>

    <p v-if="!(draft && view) && error" class="error load-error" role="alert">{{ error }}</p>

    <form v-if="draft && view" class="form" @submit.prevent="save()">
      <p v-if="view.warning" class="warning">{{ view.warning }}</p>

      <div class="field">
        <label for="root">Dossiers indexés</label>
        <ul v-if="draft.roots.length" class="roots">
          <li v-for="(r, i) in draft.roots" :key="r" class="row">
            <span class="root-path" :title="r">{{ r }}</span>
            <button type="button" class="secondary" :aria-label="`Retirer ${r}`" @click="removeRoot(i)">Retirer</button>
          </li>
        </ul>
        <div class="row">
          <input
            id="root"
            v-model="typed"
            type="text"
            spellcheck="false"
            placeholder="D:\Cours"
            aria-label="Dossier à ajouter"
            @keydown.enter.prevent="addRoot(typed)"
          />
          <button type="button" class="secondary" @click="choose">Ajouter un dossier…</button>
        </div>
        <p class="hint">
          Tout ce qu'ils contiennent est indexé, sous-dossiers compris, puis tenu à jour. Un dossier ne peut pas être
          dans un autre.
        </p>
      </div>

      <div class="field">
        <label class="check">
          <input v-model="draft.ocr" type="checkbox" />
          Lire le texte des images et des PDF scannés (OCR)
        </label>
        <p class="hint">
          Une à plusieurs secondes par image, la première fois.
          <template v-if="view.tesseract">Tesseract : {{ view.tesseract }}</template>
          <strong v-else>Tesseract est introuvable : installe-le ou indique son chemin ci-dessous.</strong>
        </p>
        <input
          v-if="draft.ocr && !view.tesseract"
          v-model="draft.tesseract"
          type="text"
          spellcheck="false"
          placeholder="D:\Programs\Tesseract-OCR\tesseract.exe"
          aria-label="Chemin de tesseract.exe"
        />
      </div>

      <div class="field">
        <label class="check">
          <input v-model="draft.previews.thumbnails" type="checkbox" />
          Vignettes pour tous les fichiers
        </label>
        <p class="hint">
          L'explorateur montre l'aperçu de chaque fichier (première page d'un PDF, photo, diapositive…), demandé à
          Windows. Sans, les icônes seulement.
        </p>
        <p v-if="cacheText" class="hint cache">
          {{ cacheText }}
          <button v-if="cache && cache[0]" type="button" class="secondary" :disabled="clearing" @click="clearCache">
            Vider
          </button>
        </p>
      </div>

      <div class="field">
        <label class="check">
          <input v-model="draft.previews.full" type="checkbox" />
          Aperçu en grand (touche Espace)
        </label>
        <p class="hint">Feuilleter un PDF page par page, voir une image en entier, lire le début d'un texte.</p>
      </div>

      <div class="field">
        <label class="check">
          <input v-model="draft.restoreTabs" type="checkbox" />
          Rouvrir les onglets de la dernière fois
        </label>
        <p class="hint">Sinon, l'explorateur s'ouvre toujours sur l'accueil.</p>
      </div>

      <div class="field">
        <label for="shortcut">Raccourci pour ouvrir la fenêtre</label>
        <input id="shortcut" v-model="draft.shortcut" type="text" spellcheck="false" />
        <p v-if="view.shortcutError" class="error">{{ view.shortcutError }}</p>
        <p v-else class="hint">Par exemple <code>Alt+Shift+Space</code> ou <code>Ctrl+Shift+K</code>.</p>
      </div>

      <div class="field">
        <label class="check">
          <input v-model="draft.autostart" type="checkbox" />
          Lancer Peyl au démarrage de Windows
        </label>
        <p class="hint">Il démarre caché, dans la zone de notification, et tient l'index à jour.</p>
      </div>

      <div class="field">
        <label for="excludes">Fichiers et dossiers à ignorer</label>
        <textarea id="excludes" v-model="excludes" rows="3" spellcheck="false" placeholder="brouillons&#10;*.log"></textarea>
        <p class="hint">Un nom ou un motif par ligne, en plus de <code>node_modules</code>, <code>.git</code> et les autres habituels.</p>
      </div>

      <div v-if="confirming" class="confirm" role="alertdialog" aria-labelledby="confirm-text">
        <p id="confirm-text">
          <template v-if="removed.length">
            {{ removed.length > 1 ? "Ces dossiers ne seront plus indexés" : "Ce dossier ne sera plus indexé" }} :
            {{ removed.join(", ") }}. Leurs fichiers restent sur le disque ; seule la recherche dans leur contenu
            disparaît.
          </template>
          <template v-if="rebuilds">
            Changer l'option OCR reconstruit l'index : tout est relu, ce qui peut prendre plusieurs minutes. La
            recherche reste possible dans l'ancien index pendant ce temps.
          </template>
        </p>
        <div class="row">
          <button type="button" class="primary" @click="save(true)">
            {{ rebuilds ? "Reconstruire l'index" : "Retirer de l'index" }}
          </button>
          <button type="button" class="secondary" @click="confirming = false">Annuler</button>
        </div>
      </div>

      <div v-else class="actions">
        <button type="submit" class="primary">Enregistrer</button>
        <span v-if="saved" class="saved" role="status">Réglages enregistrés.</span>
        <span v-if="error" class="error" role="alert">{{ error }}</span>
      </div>

      <div class="field index-dir">
        <label>Emplacement de l'index</label>
        <div class="row">
          <span class="root-path" :title="view.indexDir">{{ view.indexDir }}</span>
          <button type="button" class="secondary" :disabled="moving" @click="chooseIndexDir">Déplacer…</button>
        </div>
        <div v-if="moveTarget" class="confirm" role="alertdialog" aria-labelledby="move-text">
          <p id="move-text">
            Déplacer l'index dans {{ moveTarget }} (ou dans un sous-dossier <code>IndexFiles</code> s'il n'est pas
            vide) ? L'indexation s'arrête le temps de la copie ; l'ancien emplacement n'est vidé qu'une fois la copie
            vérifiée.
          </p>
          <div class="row">
            <button type="button" class="primary" :disabled="moving" @click="moveIndex">
              {{ moving ? "Déplacement…" : "Déplacer l'index" }}
            </button>
            <button type="button" class="secondary" :disabled="moving" @click="moveTarget = null">Annuler</button>
          </div>
        </div>
        <p v-else class="hint">Sur un autre disque, s'il manque de place ici. Le CLI suit le même emplacement.</p>
      </div>

      <p class="paths">Réglages : {{ view.settingsPath }}</p>
      <p class="paths">Version installée : Peyl {{ view.version }}</p>
    </form>
  </section>
</template>

<style scoped>
.settings {
  display: flex;
  flex-direction: column;
  min-height: 0;
  flex: 1;
}

.bar {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 14px 20px;
  border-bottom: 1px solid var(--rule);
}

h1 {
  margin: 0;
  font: 600 17px / 1.3 var(--ui-display);
}

.back {
  border: 0;
  background: transparent;
  color: var(--text-2);
  cursor: pointer;
  padding: 4px 0;
}

.back:hover {
  color: var(--text);
}

.back::before {
  content: "‹ ";
}

.form {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 14px 20px 18px;
  user-select: text;
}

.field {
  margin-bottom: 18px;
  max-width: 64ch;
}

.field > label:not(.check) {
  display: block;
  font-weight: 600;
  margin-bottom: 6px;
}

.check {
  display: flex;
  align-items: center;
  gap: 8px;
  font-weight: 600;
}

.check input {
  width: 16px;
  height: 16px;
  accent-color: var(--accent);
}

.row {
  display: flex;
  gap: 8px;
}

/* Jalon 18 : la liste des dossiers indexés. */
.roots {
  list-style: none;
  margin: 0 0 8px;
  padding: 0;
}

.roots li {
  align-items: center;
  padding: 4px 0;
  border-bottom: 1px solid var(--rule);
}

.root-path {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font: 13px / 1.5 var(--code);
}

input[type="text"],
textarea {
  width: 100%;
  border: 1px solid var(--rule);
  border-radius: 6px;
  padding: 7px 9px;
  background: var(--rail);
}

textarea {
  resize: vertical;
  font: 13px / 1.5 var(--code);
}

.hint {
  margin: 6px 0 0;
  font-size: var(--t-small);
  color: var(--text-2);
}

.hint.cache {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.hint strong {
  color: var(--danger);
  font-weight: 600;
}

code {
  font: 12px var(--code);
}

.primary,
.secondary {
  flex: none;
}

.actions {
  display: flex;
  align-items: center;
  gap: 14px;
}

.saved {
  color: var(--text-2);
}

.error,
.warning {
  color: var(--danger);
  font-size: var(--t-small);
  margin: 6px 0 0;
}

.warning {
  margin: 0 0 14px;
}

.confirm {
  max-width: 64ch;
  border-left: 3px solid var(--accent);
  padding: 2px 0 2px 14px;
}

.confirm p {
  margin: 0 0 10px;
}

.index-dir {
  margin-top: 26px;
  padding-top: 16px;
  border-top: 1px solid var(--rule);
}

.index-dir .confirm {
  margin-top: 10px;
}

.paths {
  margin: 22px 0 0;
  font-size: var(--t-small);
  color: var(--text-2);
  word-break: break-all;
}
.load-error {
  margin: 18px 20px;
}
</style>
