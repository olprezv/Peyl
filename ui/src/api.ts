// Les commandes Rust (crates/app/src/main.rs) et leurs types. Aucun autre
// accès : pas de fetch, pas de plugin exposé au JavaScript.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Phase = "noFolder" | "indexing" | "watching" | "readOnly" | "error";

export interface Status {
  phase: Phase;
  root: string | null;
  docs: number;
  generation: number;
  ocr: boolean;
  message: string | null;
}

export interface Hit {
  doc: number;
  path: string;
  name: string;
  folder: string;
  ext: string;
  location: string | null;
  score: number;
}

export interface Correction {
  word: string;
  suggestions: string[];
}

export interface SearchResponse {
  seq: number;
  hits: Hit[];
  total: number;
  corrections: Correction[];
  onlyStopwords: boolean;
  micros: number;
  error: string | null;
}

export interface Fragment {
  text: string;
  hl: boolean;
}

export interface Snippet {
  doc: number;
  fragments: Fragment[];
  cutBefore: boolean;
  cutAfter: boolean;
  note: string | null;
}

export interface Settings {
  root: string | null;
  ocr: boolean;
  tesseract: string | null;
  excludes: string[];
  shortcut: string;
  autostart: boolean;
}

export interface SettingsView {
  settings: Settings;
  indexDir: string;
  settingsPath: string;
  shortcutError: string | null;
  tesseract: string | null;
  warning: string | null;
}

export const api = {
  search: (seq: number, query: string) => invoke<SearchResponse>("search", { seq, query }),
  snippets: (seq: number, docs: number[]) => invoke<Snippet[]>("snippets", { seq, docs }),
  status: () => invoke<Status>("status"),
  getSettings: () => invoke<SettingsView>("get_settings"),
  saveSettings: (settings: Settings) => invoke<SettingsView>("save_settings", { settings }),
  pickFolder: () => invoke<string | null>("pick_folder"),
  open: (path: string, reveal: boolean) => invoke<void>("open_file", { path, reveal }),
  hide: () => invoke<void>("hide_window"),
};

export const onStatus = (f: (s: Status) => void): Promise<UnlistenFn> =>
  listen<Status>("status", (e) => f(e.payload));

/** La fenêtre vient d'être montrée ; `view` : "search" ou "settings". */
export const onShown = (f: (view: string) => void): Promise<UnlistenFn> =>
  listen<string>("shown", (e) => f(e.payload));

/** Famille d'un fichier, pour la police de l'extrait et la pastille. */
export function family(ext: string): "pdf" | "office" | "code" | "image" | "text" {
  if (ext === "pdf") return "pdf";
  if (ext === "docx" || ext === "pptx") return "office";
  if (["png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif", "webp"].includes(ext)) return "image";
  if (["txt", "md", "markdown", "rst", "csv", "tex", ""].includes(ext)) return "text";
  return "code";
}

// ---------------------------------------------------------------------------
// Explorateur (jalon 10)
// ---------------------------------------------------------------------------

export type IndexStateName =
  | "outside"
  | "excluded"
  | "unsupported"
  | "pending"
  | "indexed"
  | "failed"
  | "inside";

export interface EntryView {
  name: string;
  path: string;
  dir: boolean;
  size: number;
  /** Millisecondes depuis 1970, 0 si inconnue. */
  modified: number;
  ext: string;
  hidden: boolean;
  system: boolean;
  link: boolean;
  valid: boolean;
  index: { state: IndexStateName; reason: string | null };
}

export interface Crumb {
  name: string;
  path: string;
}

export interface Listing {
  dir: string;
  parent: string | null;
  crumbs: Crumb[];
  entries: EntryView[];
  hidden: number;
  unreadable: number;
  truncated: number;
  searchable: boolean;
  select: string | null;
}

export type SortBy = "name" | "modified" | "size" | "kind";

export interface ListOptions {
  showHidden: boolean;
  sort: SortBy;
  descending: boolean;
}

export interface PlaceView {
  kind: string;
  name: string;
  path: string;
  free: number | null;
  total: number | null;
}

export interface Places {
  places: PlaceView[];
  drives: PlaceView[];
}

export interface ExplorerSearch extends SearchResponse {
  names: Hit[];
  namesTotal: number;
  /** Le dossier où la recherche a porté ; `null` : tout l'index. */
  scope: string | null;
}

export interface Preview {
  seq: number;
  path: string;
  kind: "folder" | "text" | "image" | "none";
  text: string | null;
  truncated: boolean;
  units: "pages" | "slides" | "paragraphs" | "lines" | null;
  unitCount: number;
  image: string | null;
  children: number | null;
  note: string | null;
}

export const explorer = {
  list: (path: string, options: ListOptions) => invoke<Listing>("explorer_list", { path, options }),
  places: () => invoke<Places>("explorer_places"),
  search: (seq: number, query: string, dir: string) =>
    invoke<ExplorerSearch>("explorer_search", { seq, query, dir }),
  snippets: (seq: number, docs: number[]) => invoke<Snippet[]>("explorer_snippets", { seq, docs }),
  preview: (seq: number, path: string) => invoke<Preview>("explorer_preview", { seq, path }),
  rename: (path: string, name: string) => invoke<string>("explorer_rename", { path, name }),
  newFolder: (dir: string) => invoke<string>("explorer_new_folder", { dir }),
  recycle: (paths: string[]) => invoke<void>("explorer_recycle", { paths }),
  target: () => invoke<string | null>("explorer_target"),
  open: (path: string, reveal: boolean) => invoke<void>("open_path", { path, reveal }),
};

/** Depuis la fenêtre de recherche : ouvrir l'explorateur sur ce chemin. */
export const openExplorer = (path: string | null) => invoke<void>("open_explorer", { path });

/** L'explorateur doit afficher ce chemin (il était déjà ouvert). */
export const onExplore = (f: (path: string) => void): Promise<UnlistenFn> =>
  listen<string>("explore", (e) => f(e.payload));

/** Le dossier affiché a changé sur le disque. */
export const onDirChanged = (f: (dir: string) => void): Promise<UnlistenFn> =>
  listen<string>("dir-changed", (e) => f(e.payload));
