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
