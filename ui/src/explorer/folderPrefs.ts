// Jalon 22 : ce que l'explorateur retient de chaque dossier, dans le
// localStorage de la WebView (confort seulement : sans stockage, on repart des
// valeurs par défaut).
//   - la vue choisie pour ce dossier (« Par date » dans Téléchargements, les
//     vignettes ailleurs…) et ses groupes repliés ;
//   - la dernière visite, pour le trait « dernière visite » et les nouveaux de
//     la carte Téléchargements de l'accueil.
// Au plus MAX dossiers de chaque sorte : les plus anciens sont oubliés.

import type { DateBasis } from "./groups";

const FOLDERS = "indexfiles.explorer.folders";
const VISITS = "indexfiles.explorer.visits";
const MAX = 300;

// Jalon 23 : `dategrid`, les vignettes groupées par période.
export type FolderView = "large" | "small" | "compact" | "list" | "date" | "journal" | "dategrid";
const VIEWS: readonly FolderView[] = ["large", "small", "compact", "list", "date", "journal", "dategrid"];

/** Les vues rangées par date. */
export const isDateView = (v: FolderView | undefined): v is "date" | "journal" | "dategrid" =>
  v === "date" || v === "journal" || v === "dategrid";

export interface FolderPrefs {
  view?: FolderView;
  /** Groupes repliés (mise en page par date). */
  collapsed?: string[];
  /** La date qui range (jalon 23) : arrivée ou modification. */
  basis?: DateBasis;
  /** Pour oublier les plus anciens. */
  at?: number;
}

/** La clé d'un dossier : sans casse ni barre finale (`C:\DL\` = `c:\dl`). */
export const folderKey = (dir: string) => dir.toLowerCase().replace(/[\\/]+$/, "");

function read<T>(name: string): Record<string, T> {
  try {
    const raw = localStorage.getItem(name);
    const value = raw ? JSON.parse(raw) : {};
    return value && typeof value === "object" && !Array.isArray(value) ? value : {};
  } catch {
    return {};
  }
}

function write(name: string, value: Record<string, unknown>, age: (v: unknown) => number) {
  const keys = Object.keys(value);
  if (keys.length > MAX) {
    keys.sort((a, b) => age(value[b]) - age(value[a]));
    for (const k of keys.slice(MAX)) delete value[k];
  }
  try {
    localStorage.setItem(name, JSON.stringify(value));
  } catch {
    // Stockage indisponible : tant pis.
  }
}

export function folderPrefs(dir: string): FolderPrefs {
  const p = read<FolderPrefs>(FOLDERS)[folderKey(dir)] ?? {};
  return {
    view: p.view && VIEWS.includes(p.view) ? p.view : undefined,
    collapsed: Array.isArray(p.collapsed) ? p.collapsed.filter((k) => typeof k === "string") : [],
    basis: p.basis === "arrival" || p.basis === "modified" ? p.basis : undefined,
  };
}

export function saveFolderPrefs(dir: string, prefs: FolderPrefs) {
  const all = read<FolderPrefs>(FOLDERS);
  all[folderKey(dir)] = { ...prefs, at: Date.now() };
  write(FOLDERS, all, (v) => (v as FolderPrefs)?.at ?? 0);
}

/** La dernière visite enregistrée de ce dossier (ms), `null` si aucune. */
export function lastVisit(dir: string): number | null {
  const t = read<number>(VISITS)[folderKey(dir)];
  return typeof t === "number" && t > 0 ? t : null;
}

export function recordVisit(dir: string, at = Date.now()) {
  const all = read<number>(VISITS);
  all[folderKey(dir)] = at;
  write(VISITS, all, (v) => (typeof v === "number" ? v : 0));
}
