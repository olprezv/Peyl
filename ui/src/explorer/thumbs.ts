// Les vignettes (jalon 14), partagées par la grille, l'accueil et l'aperçu.
// Les tuiles visibles demandent leurs vignettes ; les demandes du moment sont
// groupées par lots, et chaque lot porte la « génération » courante : en
// changeant de dossier, `nextGeneration()` périme ce qui attend encore côté
// Rust (le thread des vignettes saute ces demandes sans lire le disque).
//
// La clé d'une vignette contient la date de modification du fichier : un
// fichier modifié refait la sienne. Le cache est borné en octets (une photo
// donne une vignette d'environ 100 Ko, une page de cours quelques Ko).
import { reactive } from "vue";
import { media, type ThumbView } from "../api";

/** Les vignettes reçues, par `taille|date|chemin`. */
export const thumbs = reactive(new Map<string, ThumbView>());

/** Budget du cache de l'interface (texte `data:`), environ 48 Mo. */
const BUDGET = 48 << 20;
const BATCH = 4;
const LANES = 2;
let lanes = 0;

// La génération ne repart jamais en arrière : la fenêtre de l'explorateur
// peut être fermée puis recréée, alors que le Rust garde la plus haute vue.
let generation = Date.now();
let bytes = 0;
const asked = new Set<string>();
/** Les demandes en attente, dans l'ordre d'arrivée (servies de la plus récente
 * à la plus ancienne : les tuiles visibles en dernier passent d'abord). */
let pending: Array<{ key: string; path: string; size: number }> = [];
let scheduled = false;

export const keyOf = (path: string, size: number, stamp = 0) => `${size}|${stamp}|${path}`;

export function thumbOf(path: string, size: number, stamp = 0): ThumbView | undefined {
  return thumbs.get(keyOf(path, size, stamp));
}

/** Le dossier affiché a changé : les demandes en file sont périmées. */
export function nextGeneration() {
  generation += 1;
  for (const p of pending) asked.delete(p.key);
  pending = [];
}

/** Demande les vignettes de ces fichiers (sans attendre) ; `thumbs` se remplit.
 * `stamp` : la date de modification (0 si inconnue). */
export function want(items: Iterable<{ path: string; stamp?: number }>, size: number) {
  let added = false;
  for (const { path, stamp = 0 } of items) {
    const key = keyOf(path, size, stamp);
    if (asked.has(key)) continue;
    asked.add(key);
    pending.push({ key, path, size });
    added = true;
  }
  if (!added || scheduled) return;
  scheduled = true;
  queueMicrotask(() => void drain());
}

function store(key: string, view: ThumbView) {
  const cost = (view.image?.length ?? 0) + 64;
  while (bytes + cost > BUDGET && thumbs.size) {
    const oldest = thumbs.keys().next().value as string;
    bytes -= (thumbs.get(oldest)?.image?.length ?? 0) + 64;
    thumbs.delete(oldest);
    asked.delete(oldest);
  }
  thumbs.set(key, view);
  bytes += cost;
}

async function drain() {
  scheduled = false;
  // Jalon 15 : deux lots en vol au plus. Le Rust a deux threads ; un lot qui
  // attend un PDF lent ne retient plus les vignettes suivantes.
  while (pending.length && lanes < LANES) {
    lanes += 1;
    void lane().finally(() => {
      lanes -= 1;
      if (pending.length) void drain();
    });
  }
}

async function lane() {
  while (pending.length) {
    const mine = generation;
    // Les plus récentes d'abord, groupées par taille.
    const size = pending[pending.length - 1].size;
    const batch: typeof pending = [];
    for (let i = pending.length - 1; i >= 0 && batch.length < BATCH; i--) {
      if (pending[i].size === size) batch.push(...pending.splice(i, 1));
    }
    let views: ThumbView[] = [];
    try {
      views = await media.thumbnails(mine, batch.map((b) => b.path), size);
    } catch {
      batch.forEach((b) => asked.delete(b.key));
      continue;
    }
    views.forEach((v, i) => {
      const key = batch[i].key;
      if (v.skipped) asked.delete(key);
      else store(key, v);
    });
  }
}

/** Oublie tout (réglage « vignettes » coupé). */
export function forget() {
  thumbs.clear();
  asked.clear();
  pending = [];
  bytes = 0;
}
