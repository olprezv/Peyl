// Les vignettes (jalons 14 à 16), partagées par la grille, l'accueil et l'aperçu.
// Les tuiles visibles demandent leurs vignettes ; les demandes du moment sont
// groupées par lots, et chaque lot porte la « génération » courante : en
// changeant de dossier, `nextGeneration()` périme ce qui attend encore côté
// Rust (le thread des vignettes saute ces demandes sans lire le disque).
//
// Jalon 16 :
// - une vignette n'est plus une image en base64 mais une **adresse**
//   (`http://ifimg.localhost/<id>.png`) que la WebView charge et décode
//   elle-même : la Map ne garde que de petits objets ;
// - chaque demandeur (`owner` : la grille, l'accueil, l'aperçu) redonne à
//   chaque fois **tout** ce qu'il montre ; ce qu'il ne montre plus est retiré
//   de la file avant d'être fait (un défilement rapide ne fait plus produire
//   les vignettes de toutes les tuiles traversées).
//
// La clé d'une vignette contient la date de modification du fichier : un
// fichier modifié refait la sienne.
import { reactive } from "vue";
import { media, type ThumbView } from "../api";

/** Les vignettes reçues, par `taille|date|chemin`. */
export const thumbs = reactive(new Map<string, ThumbView>());

/** Au plus ce nombre de vignettes connues (des adresses : quelques centaines
 * d'octets chacune). */
const MAX_KNOWN = 6000;
const BATCH = 4;
const LANES = 2;
let lanes = 0;

// La génération ne repart jamais en arrière : la fenêtre de l'explorateur
// peut être fermée puis recréée, alors que le Rust garde la plus haute vue.
let generation = Date.now();
const asked = new Set<string>();
interface Pending {
  key: string;
  path: string;
  size: number;
  owner: string;
}
/** Les demandes en attente, dans l'ordre d'arrivée (servies de la plus récente
 * à la plus ancienne : les tuiles visibles en dernier passent d'abord). */
let pending: Pending[] = [];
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
 * `stamp` : la date de modification (0 si inconnue). `owner` : qui les montre ;
 * ses demandes précédentes absentes de celle-ci sont retirées de la file. */
export function want(items: Iterable<{ path: string; stamp?: number }>, size: number, owner = "") {
  const now = new Set<string>();
  const fresh: Pending[] = [];
  for (const { path, stamp = 0 } of items) {
    const key = keyOf(path, size, stamp);
    now.add(key);
    if (asked.has(key)) continue;
    asked.add(key);
    fresh.push({ key, path, size, owner });
  }
  if (owner) {
    pending = pending.filter((p) => {
      if (p.owner !== owner || now.has(p.key)) return true;
      asked.delete(p.key);
      return false;
    });
  }
  pending.push(...fresh);
  if (!fresh.length || scheduled) return;
  scheduled = true;
  queueMicrotask(() => void drain());
}

/** Une image n'a pas pu être chargée (sortie du cache du Rust) : on l'oublie
 * pour qu'elle soit redemandée. */
export function failed(path: string, size: number, stamp = 0) {
  const key = keyOf(path, size, stamp);
  thumbs.delete(key);
  asked.delete(key);
}

function store(key: string, view: ThumbView) {
  while (thumbs.size >= MAX_KNOWN) {
    const oldest = thumbs.keys().next().value as string;
    thumbs.delete(oldest);
    asked.delete(oldest);
  }
  thumbs.set(key, view);
}

async function drain() {
  scheduled = false;
  // Deux lots en vol au plus (jalon 15) : le Rust a deux threads ; un lot qui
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
    const batch: Pending[] = [];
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

/** Oublie tout (réglage « vignettes » coupé, cache vidé). */
export function forget() {
  thumbs.clear();
  asked.clear();
  pending = [];
}

/** La taille à demander pour un cadre de `css` pixels : celle de l'écran
 * (densité de pixels), arrondie au pas de 32 (moins de tailles différentes,
 * donc plus de vignettes réutilisées). */
export function requestSize(css: number): number {
  const dpr = Math.min(2, Math.max(1, window.devicePixelRatio || 1));
  return Math.min(1024, Math.ceil((css * dpr) / 32) * 32);
}
