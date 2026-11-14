// Les vignettes (jalon 14), partagées par la grille, l'accueil et l'aperçu.
// Les tuiles visibles demandent leurs vignettes ; les demandes du moment sont
// groupées par lots, et chaque lot porte la « génération » courante : en
// changeant de dossier, `nextGeneration()` périme ce qui attend encore côté
// Rust (le thread des vignettes saute ces demandes sans lire le disque).
import { reactive } from "vue";
import { media, type ThumbView } from "../api";

/** Les vignettes reçues, par `taille|chemin`. */
export const thumbs = reactive(new Map<string, ThumbView>());

/** Au-delà, les plus anciennes sont oubliées (le cache Rust les garde). */
const LIMIT = 1500;
const BATCH = 6;

let generation = 1;
const asked = new Set<string>();
const pending = new Map<number, Set<string>>();
let scheduled = false;

export const keyOf = (path: string, size: number) => `${size}|${path}`;

export function thumbOf(path: string, size: number): ThumbView | undefined {
  return thumbs.get(keyOf(path, size));
}

/** Le dossier affiché a changé : les demandes en file sont périmées. */
export function nextGeneration() {
  generation += 1;
  // Les demandes non servies pourront être refaites.
  for (const [size, paths] of pending) for (const p of paths) asked.delete(keyOf(p, size));
  pending.clear();
}

/** Demande les vignettes de ces chemins (sans attendre) ; `thumbs` se remplit. */
export function want(paths: Iterable<string>, size: number) {
  let added = false;
  for (const path of paths) {
    const key = keyOf(path, size);
    if (asked.has(key)) continue;
    asked.add(key);
    let set = pending.get(size);
    if (!set) pending.set(size, (set = new Set()));
    set.add(path);
    added = true;
  }
  if (!added || scheduled) return;
  scheduled = true;
  queueMicrotask(() => void drain());
}

async function drain() {
  scheduled = false;
  const mine = generation;
  const work = [...pending].flatMap(([size, set]) => [...set].map((path) => ({ size, path })));
  pending.clear();
  for (let i = 0; i < work.length; i += BATCH) {
    const slice = work.slice(i, i + BATCH);
    const bySize = new Map<number, string[]>();
    for (const w of slice) bySize.set(w.size, [...(bySize.get(w.size) ?? []), w.path]);
    for (const [size, paths] of bySize) {
      let views: ThumbView[] = [];
      try {
        views = await media.thumbnails(mine, paths, size);
      } catch {
        paths.forEach((p) => asked.delete(keyOf(p, size)));
        continue;
      }
      for (const v of views) {
        const key = keyOf(v.path, size);
        if (v.skipped) asked.delete(key);
        else {
          if (thumbs.size >= LIMIT) {
            const oldest = thumbs.keys().next().value;
            if (oldest !== undefined) {
              thumbs.delete(oldest);
              asked.delete(oldest);
            }
          }
          thumbs.set(key, v);
        }
      }
    }
    // Un autre dossier entre-temps : le reste de ce lot est abandonné.
    if (mine !== generation) {
      for (const w of work.slice(i + BATCH)) asked.delete(keyOf(w.path, w.size));
      return;
    }
  }
}

/** Oublie tout (réglage « vignettes » coupé, fichiers modifiés). */
export function forget(path?: string) {
  if (path === undefined) {
    thumbs.clear();
    asked.clear();
    return;
  }
  for (const key of [...thumbs.keys()]) {
    if (key.endsWith(`|${path}`)) {
      thumbs.delete(key);
      asked.delete(key);
    }
  }
}
