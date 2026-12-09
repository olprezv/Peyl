// Les commandes Rust (crates/app/src/main.rs) et leurs types. Aucun autre
// accès : pas de fetch, pas de plugin exposé au JavaScript.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Phase = "noFolder" | "indexing" | "watching" | "readOnly" | "error";

export interface Status {
  phase: Phase;
  /** Jalon 18 : les dossiers indexés (plusieurs). */
  roots: string[];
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
  /** Jalon 11 : page (PDF) ou ligne (texte), pour ouvrir au bon endroit. */
  page: number | null;
  line: number | null;
  score: number;
  /** Jalon 17 : un dossier, trouvé par son nom. */
  isDir: boolean;
}

export interface Correction {
  word: string;
  suggestions: string[];
}

export interface SearchResponse {
  seq: number;
  hits: Hit[];
  total: number;
  /** Fichiers et dossiers dont le nom contient les mots, indexés ou non
   * (jalon 17 : aussi dans la fenêtre de recherche). Pas d'extraits. */
  names: Hit[];
  namesTotal: number;
  /** Liste des noms incomplète (catalogue en cours, dossier trop grand). */
  namesPartial: boolean;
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
  /** Jalon 18 : les dossiers indexés, jamais l'un dans l'autre. */
  roots: string[];
  ocr: boolean;
  tesseract: string | null;
  excludes: string[];
  shortcut: string;
  autostart: boolean;
  /** Jalon 14 : vignettes et aperçu en grand. */
  previews: { thumbnails: boolean; full: boolean };
  /** Jalon 25 : rouvrir les onglets de la dernière fois (sinon, l'accueil seul). */
  restoreTabs: boolean;
}

export interface SettingsView {
  settings: Settings;
  indexDir: string;
  settingsPath: string;
  shortcutError: string | null;
  tesseract: string | null;
  warning: string | null;
  /** Version compilée : numéro, commit et sa date (« 0.1.0 · a1b2c3d du 2026-12-09 »). */
  version: string;
}

export const api = {
  search: (seq: number, query: string) => invoke<SearchResponse>("search", { seq, query }),
  snippets: (seq: number, docs: number[]) => invoke<Snippet[]>("snippets", { seq, docs }),
  status: () => invoke<Status>("status"),
  getSettings: () => invoke<SettingsView>("get_settings"),
  saveSettings: (settings: Settings) => invoke<SettingsView>("save_settings", { settings }),
  pickFolder: () => invoke<string | null>("pick_folder"),
  /** Jalon 18 : déplace l'index (copié, vérifié, puis retiré de l'ancien emplacement). */
  moveIndex: (dest: string) => invoke<SettingsView>("move_index", { dest }),
  open: (path: string, reveal: boolean, at: At | null = null) => invoke<void>("open_file", { path, reveal, at }),
  hide: () => invoke<void>("hide_window"),
};

export const onStatus = (f: (s: Status) => void): Promise<UnlistenFn> =>
  listen<Status>("status", (e) => f(e.payload));

/** La fenêtre vient d'être montrée ; `view` : "search" ou "settings". */
// Jalon 16 : un texte de recherche envoyé par Norl (`indexfiles-app --search`).
export const onSearchText = (f: (text: string) => void): Promise<UnlistenFn> =>
  listen<string>("search-text", (e) => f(e.payload));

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
  /** Jalon 22 : création sur ce disque (arrivée du fichier), 0 si inconnue. */
  created: number;
  ext: string;
  hidden: boolean;
  system: boolean;
  link: boolean;
  valid: boolean;
  index: { state: IndexStateName; reason: string | null };
  /** Clé de son icône de Windows : `dir`, `.pdf`, ou le chemin d'un `.exe`. */
  icon: string;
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
  /** Jalon 22 : lire un dossier sans le surveiller (carte Téléchargements). */
  peek: (path: string, options: ListOptions) => invoke<Listing>("explorer_peek", { path, options }),
  places: () => invoke<Places>("explorer_places"),
  search: (seq: number, query: string, dir: string) =>
    invoke<ExplorerSearch>("explorer_search", { seq, query, dir }),
  snippets: (seq: number, docs: number[]) => invoke<Snippet[]>("explorer_snippets", { seq, docs }),
  preview: (seq: number, path: string) => invoke<Preview>("explorer_preview", { seq, path }),
  // Jalon 16 : l'aperçu Office maison (DOCX, PPTX, XLSX lus sans Office).
  document: (path: string) => invoke<DocumentView>("explorer_document", { path }),
  rename: (path: string, name: string) => invoke<string>("explorer_rename", { path, name }),
  newFolder: (dir: string) => invoke<string>("explorer_new_folder", { dir }),
  recycle: (paths: string[]) => invoke<void>("explorer_recycle", { paths }),
  /** Jalon 17 : ouvre la Corbeille de Windows. */
  recycleBin: () => invoke<void>("explorer_recycle_bin"),
  target: () => invoke<ExploreTarget | null>("explorer_target"),
  open: (path: string, reveal: boolean, at: At | null = null) => invoke<void>("open_path", { path, reveal, at }),
  icons: (keys: string[]) => invoke<IconView[]>("explorer_icons", { keys }),
  subdirs: (path: string, showHidden: boolean) => invoke<Crumb[]>("explorer_subdirs", { path, showHidden }),
  transfer: (sources: string[], dest: string, mode: TransferMode) =>
    invoke<number>("explorer_transfer", { sources, dest, mode }),
  cancelTransfer: (id: number) => invoke<boolean>("explorer_cancel_transfer", { id }),
  // Jalon 18 : le presse-papiers de Windows pour les fichiers (CF_HDROP).
  clipboardState: () => invoke<ClipboardView>("explorer_clipboard_state"),
  clipboardRead: () => invoke<ClipboardView>("explorer_clipboard_read"),
  clipboardWrite: (paths: string[], mode: TransferMode) => invoke<number>("explorer_clipboard_write", { paths, mode }),
  clipboardClear: (seq: number) => invoke<boolean>("explorer_clipboard_clear", { seq }),
};

/** Le presse-papiers de Windows (jalon 18). `seq` change à chaque écriture,
 * par n'importe quel programme ; `paths` n'est rempli que par une lecture. */
export interface ClipboardView {
  seq: number;
  hasFiles: boolean;
  paths: string[];
  mode: TransferMode;
}

/** Depuis l'explorateur : ouvrir les réglages (jalon 12). */
export const openSettings = () => invoke<void>("open_settings");

/** Depuis la fenêtre de recherche : ouvrir l'explorateur sur ce chemin. */
export const openExplorer = (path: string | null) => invoke<void>("open_explorer", { path });

/** Un téléchargement en cours : écrit par Norl (`downloads-progress.json`), ou
 * déduit d'un fichier qui grossit (autres navigateurs : `total` et `speed` à 0). */
export interface DownloadProgress {
  path: string;
  filename: string;
  received: number;
  /** 0 si inconnue. */
  total: number;
  /** Octets par seconde, 0 si inconnue. */
  speed: number;
  state: "progressing" | "paused" | "interrupted";
  startTime: number;
  /** Fichier dangereux mis à l'écart par Norl, qui attend « Garder ». */
  awaiting: boolean;
}

/** Les téléchargements de Norl en cours (lus sur le disque). */
export const downloadsProgress = () => invoke<DownloadProgress[]>("downloads_progress");

/** Jalon 23 : fichiers au contenu identique (comparés octet par octet) ;
 * `keep` est celui qu'on garde (le nom d'origine, sinon le premier arrivé). */
export interface DuplicateGroup {
  keep: string;
  copies: string[];
  size: number;
}
export interface Duplicates {
  groups: DuplicateGroup[];
  /** Lecture pas finie : redemander plus tard. */
  partial: boolean;
}
export const downloadsDuplicates = (path: string) => invoke<Duplicates>("downloads_duplicates", { path });

/** Ce que l'explorateur ouvre à sa création : un chemin, ou l'accueil
 * (`--explorer --home`). */
export type ExploreTarget = { kind: "path"; path: string } | { kind: "home" };

/** L'explorateur doit afficher ce chemin (il était déjà ouvert). */
export const onExplore = (f: (path: string) => void): Promise<UnlistenFn> =>
  listen<string>("explore", (e) => f(e.payload));

/** L'explorateur doit afficher l'accueil (`--explorer --home`, déjà ouvert). */
export const onExploreHome = (f: () => void): Promise<UnlistenFn> => listen("explore-home", () => f());

/** Le dossier affiché a changé sur le disque. */
export const onDirChanged = (f: (dir: string) => void): Promise<UnlistenFn> =>
  listen<string>("dir-changed", (e) => f(e.payload));

// ---------------------------------------------------------------------------
// Jalon 11
// ---------------------------------------------------------------------------

/** Où ouvrir un document : la page d'un PDF, la ligne d'un texte. */
export interface At {
  page: number | null;
  line: number | null;
}

export const atOf = (hit: Hit): At | null =>
  hit.page != null || hit.line != null ? { page: hit.page, line: hit.line } : null;

export interface IconView {
  key: string;
  image: string | null;
  typeName: string | null;
}

export type TransferMode = "copy" | "move";

export interface TransferView {
  id: number;
  mode: TransferMode;
  state: "queued" | "running" | "done";
  dest: string;
  items: number;
  doneBytes: number;
  totalBytes: number;
  doneFiles: number;
  totalFiles: number;
  current: string | null;
  cancelled: boolean;
  failures: Array<{ path: string; reason: string }>;
  linksSkipped: number;
  /** Déjà dans la destination : rien à faire. */
  unchanged: number;
  targets: string[];
}

/** Un transfert a avancé (ou s'est fini). */
export const onTransfer = (f: (t: TransferView) => void): Promise<UnlistenFn> =>
  listen<TransferView>("transfer", (e) => f(e.payload));

// ---------------------------------------------------------------------------
// Jalon 14 : vignettes, pages de PDF, accueil
// ---------------------------------------------------------------------------

export interface ThumbView {
  path: string;
  /** `data:image/png;base64,…`, ou `null`. */
  image: string | null;
  /** Vraie vignette (le contenu du fichier) ; sinon, une grande icône. */
  real: boolean;
  width: number;
  height: number;
  /** Demande périmée (dossier quitté) : à redemander au besoin. */
  skipped: boolean;
}

export interface PageView {
  path: string;
  page: number;
  /** 0 : PDF illisible. */
  pageCount: number;
  image: string | null;
  width: number;
  height: number;
}

export interface HomeItemView {
  path: string;
  name: string;
  label: string | null;
  color: string;
  customColor: boolean;
  exists: boolean;
}

export interface HomeView {
  places: HomeItemView[];
  courses: HomeItemView[];
  coursesTitle: string;
  drives: PlaceView[];
  customized: boolean;
  palette: string[];
  /** Jalon 22 : le dossier Téléchargements de Windows, s'il existe. */
  downloads: string | null;
  /** Jalon 22 : montrer la carte « Téléchargements ». */
  showDownloads: boolean;
}

export interface HomeItem {
  path: string;
  label: string | null;
  color: string | null;
}

export interface HomeConfig {
  places: HomeItem[];
  courses: HomeItem[];
  coursesTitle: string;
  downloads: boolean;
}

export interface RecentView {
  path: string;
  name: string;
  ext: string;
  modified: number;
}

export interface CardView {
  path: string;
  files: number;
  truncated: boolean;
  recent: RecentView[];
  error: string | null;
}

export const media = {
  thumbnails: (generation: number, paths: string[], size: number) =>
    invoke<ThumbView[]>("explorer_thumbnails", { generation, paths, size }),
  pdfPage: (path: string, page: number, size: number) => invoke<PageView>("explorer_pdf_page", { path, page, size }),
  // Jalon 15 : le cache des vignettes sur le disque, [images, octets].
  cacheInfo: () => invoke<[number, number]>("thumbs_cache_info"),
  cacheClear: () => invoke<[number, number]>("thumbs_cache_clear"),
  // Jalon 16 : l'adresse d'une photo, d'une vidéo ou d'un son (protocole ifmedia).
  url: (path: string) => invoke<string | null>("media_url", { path }),
};

export const home = {
  get: () => invoke<HomeView>("home_get"),
  save: (config: HomeConfig) => invoke<HomeView>("home_save", { config }),
  reset: () => invoke<HomeView>("home_reset"),
  card: (path: string, recent: number) => invoke<CardView>("home_card", { path, recent }),
};

// --- Jalon 25 : les favoris de l'explorateur (`<données>\favoris.json`)
export interface FavoriteView {
  path: string;
  name: string;
  /** Le dossier existe encore (sinon : clé débranchée, dossier déplacé…). */
  exists: boolean;
}

export const favorites = {
  get: () => invoke<FavoriteView[]>("favorites_get"),
  /** La liste entière, dans l'ordre : ajout, retrait et rangement. */
  save: (paths: string[]) => invoke<FavoriteView[]>("favorites_save", { paths }),
};

/** La configuration à enregistrer, depuis ce que l'accueil affiche. */
export function homeConfig(view: HomeView): HomeConfig {
  const item = (i: HomeItemView): HomeItem => ({ path: i.path, label: i.label, color: i.customColor ? i.color : null });
  return {
    places: view.places.map(item),
    courses: view.courses.map(item),
    coursesTitle: view.coursesTitle,
    downloads: view.showDownloads,
  };
}

// --- Jalon 16 : l'aperçu Office maison
export interface RunView {
  text: string;
  bold: boolean;
  italic: boolean;
  underline: boolean;
  /** Centièmes de point (diapositives, jalon 19). */
  size: number | null;
  /** `0xRRGGBB` (diapositives en couleurs, jalon 20). */
  color: number | null;
}

export type BlockView =
  | { type: "heading"; level: number; runs: RunView[] }
  | {
      type: "paragraph";
      runs: RunView[];
      bullet: number | null;
      align: "left" | "center" | "right" | "justify" | null;
      size: number | null;
    }
  | { type: "table"; rows: string[][] }
  | { type: "image"; url: string | null }
  | { type: "chart"; chart: ChartView };

/** Un graphique d'Office (jalon 20), dessiné en SVG par ChartView. */
export interface ChartView {
  kind: "bar" | "column" | "line" | "area" | "pie" | "doughnut";
  grouping: "clustered" | "stacked" | "percent";
  title: string | null;
  categories: string[];
  series: { name: string; values: (number | null)[]; color: number | null; pointColors: (number | null)[] }[];
}

export interface SectionView {
  title: string | null;
  blocks: BlockView[];
  /** Diapositives : la place de chaque forme (jalon 19), sinon lecture linéaire. */
  layout: LayoutView | null;
}

/** Une forme d'une diapo : place en dix-millièmes, blocs `blocks[start..end]`. */
export interface FrameView {
  x: number;
  y: number;
  w: number;
  h: number;
  start: number;
  end: number;
  title: boolean;
  /** Réduction du texte, en cent-millièmes. */
  fontScale: number;
  anchor: "top" | "middle" | "bottom";
  /** Jalon 20 : `0xRRGGBB` ; épaisseur du contour en centièmes de point. */
  fill: number | null;
  line: { color: number; width: number } | null;
  geometry: "rect" | "roundRect" | "ellipse" | "other";
  textColor: number | null;
}

export interface LayoutView {
  /** Taille de la diapo, en points. */
  width: number;
  height: number;
  /** Centièmes de point. */
  titleSize: number;
  frames: FrameView[];
  /** `null` : diapo dessinée sans couleurs (jalon 20). */
  background: number | null;
}

export interface DocumentView {
  path: string;
  kind: "word" | "slides" | "sheets";
  sections: SectionView[];
  skippedImages: number;
  /** Graphiques non montrés (jalon 20). */
  skippedCharts: number;
  truncated: boolean;
}

/** Les extensions que l'aperçu en grand montre tels quels (jalon 16). */
export const VIDEO_EXT = new Set(["mp4", "m4v", "webm", "mov"]);
export const AUDIO_EXT = new Set(["mp3", "m4a", "aac", "wav", "ogg", "oga", "opus", "flac"]);
export const OFFICE_EXT = new Set(["docx", "docm", "pptx", "pptm", "xlsx", "xlsm"]);

// --- Jalon 16 : le lien avec Norl (le navigateur de l'auteur)
export interface OriginView {
  host: string | null;
  pageUrl: string | null;
  fileUrl: string | null;
}

export interface WebInfo {
  /** Norl est installé. */
  norl: boolean;
  /** Norl sait ouvrir ce fichier (`.html`, raccourci `.url`). */
  opens: boolean;
  /** La page d'où le fichier a été téléchargé, si Windows l'a gardée. */
  origin: OriginView | null;
}

export const web = {
  info: (path: string) => invoke<WebInfo>("web_info", { path }),
  /** Ouvre une adresse web, ou un fichier que Norl sait ouvrir. */
  open: (target: { path?: string; url?: string }) =>
    invoke<void>("open_web", { path: target.path ?? null, url: target.url ?? null }),
  /** Le texte reçu par `--search` au lancement. */
  takeSearch: () => invoke<string | null>("take_search"),
};

// --- Jalon 18 : la Corbeille dans l'explorateur (lister, restaurer).
export interface BinItemView {
  /** À renvoyer à `bin.restore` (le chemin de la fiche `$I…`). */
  id: string;
  name: string;
  /** Chemin d'origine complet. */
  original: string;
  /** Dossier d'origine. */
  folder: string;
  /** Date de suppression (ms depuis 1970). */
  deleted: number;
  size: number;
  dir: boolean;
  ext: string;
  icon: string;
}

export interface BinView {
  items: BinItemView[];
  drives: string[];
  problems: string[];
}

export interface RestoredView {
  id: string;
  name: string;
  target: string | null;
  renamed: boolean;
  recreated: boolean;
  error: string | null;
}

export const bin = {
  list: () => invoke<BinView>("recycle_bin_list"),
  /** Restaure à l'emplacement d'origine ; jamais d'écrasement (`x (2)`). */
  restore: (ids: string[]) => invoke<RestoredView[]>("recycle_bin_restore", { ids }),
  /** Ouvre la Corbeille de Windows. */
  openInWindows: () => invoke<void>("explorer_recycle_bin"),
};
/** Une couleur `0xRRGGBB` en `#rrggbb` (jalon 20) : seuls des chiffres passent. */
export function rgbCss(c: number): string {
  return `#${(Math.trunc(c) & 0xffffff).toString(16).padStart(6, "0")}`;
}
