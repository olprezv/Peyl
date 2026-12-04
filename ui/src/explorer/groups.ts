// Jalon 22 : un dossier rangé par date d'arrivée, comme Téléchargements dans
// l'Explorateur de Windows. Deux mises en page :
//   - `date` : des groupes repliables (Aujourd'hui, Hier, Plus tôt cette
//     semaine…), chacun avec son nombre de fichiers et sa taille ;
//   - `journal` : une frise, un repère par jour pour les deux dernières
//     semaines, puis par semaine, puis par mois.
// Dans les deux, les téléchargements en cours sont en tête, les dossiers en
// bas, et les copies d'un même nom (« x (1).pdf », « x (2).pdf ») sont repliées
// sous la plus récente.
//
// Module pur (aucun accès à la page ni au stockage) : testé par
// `npm test` (tests/groups.test.ts, `node --test`).
import type { DownloadProgress, EntryView } from "../api";

export type GroupMode = "date" | "journal";

/** Jalon 23 : la date qui range les fichiers. `arrival` (création sur ce
 * disque, Téléchargements) ou `modified` (dernière modification, les autres
 * dossiers par défaut). */
export type DateBasis = "arrival" | "modified";

const DAY = 86_400_000;

/** La clé d'un chemin dans une table de progression. */
export const pathKey = (path: string) => path.toLowerCase();

/** Inachevé : extension d'un navigateur (`.crdownload`…), ou listé en cours
 * (Norl écrit sous le nom final, voir `downloads-progress.json`). */
export function inProgress(e: EntryView, progress?: ReadonlyMap<string, DownloadProgress>): boolean {
  return !e.dir && (isPartial(e) || !!progress?.has(pathKey(e.path)));
}

/** « encore 40 s », « encore 3 min », « encore 1 h 05 ». */
export function remaining(seconds: number): string {
  const s = Math.max(1, Math.round(seconds));
  if (s < 60) return `encore ${s} s`;
  const m = Math.round(s / 60);
  if (m < 60) return `encore ${m} min`;
  return `encore ${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")}`;
}

/** Ce qu'on dit d'un téléchargement : « 120 Mo sur 412 Mo · encore 2 min ».
 * `fmt` met une taille en forme (passée ici : ce module n'importe rien). */
export function progressLabel(p: DownloadProgress, fmt: (bytes: number) => string): string {
  const amount = p.total > 0 ? `${fmt(p.received)} sur ${fmt(p.total)}` : `${fmt(p.received)} reçus`;
  if (p.state === "paused") return `en pause · ${amount}`;
  if (p.state === "interrupted") return `interrompu · ${amount}`;
  if (p.total > 0 && p.speed > 0) return `${amount} · ${remaining((p.total - p.received) / p.speed)}`;
  return amount;
}

/** La part reçue (0 à 1), `null` si la taille totale est inconnue. */
export function progressRatio(p: DownloadProgress): number | null {
  return p.total > 0 ? Math.min(1, Math.max(0, p.received / p.total)) : null;
}

/** Le moment où le fichier est arrivé : sa création sur ce disque, sinon sa
 * modification (date de création inconnue). */
export function arrival(e: EntryView): number {
  return e.created > 0 ? e.created : e.modified;
}

/** Au moins autant de fichiers créés dans la même minute : un dossier copié ou
 * déplacé d'un disque à l'autre, pas des téléchargements. */
export const BULK_MIN = 20;
const MINUTE = 60_000;

/** Les fichiers créés en bloc (copie ou déplacement d'un dossier : `BULK_MIN`
 * fichiers ou plus dans la même minute) et modifiés avant leur création ont
 * perdu leur vraie date d'arrivée : on prend leur modification à la place.
 * Les autres entrées sont rendues telles quelles (même objet) ; sans bloc,
 * `all` lui-même. Exemple : Téléchargements déplacé sur `D:\` le 12/11, ses
 * 841 fichiers « créés » ce jour-là. */
export function settleArrivals<T extends EntryView>(all: readonly T[]): readonly T[] {
  const counts = new Map<number, number>();
  for (const e of all) {
    if (e.created <= 0) continue;
    const m = Math.floor(e.created / MINUTE);
    counts.set(m, (counts.get(m) ?? 0) + 1);
  }
  if (![...counts.values()].some((n) => n >= BULK_MIN)) return all;
  const bulk = (e: T) => e.created > 0 && e.modified > 0 && e.modified < e.created && (counts.get(Math.floor(e.created / MINUTE)) ?? 0) >= BULK_MIN;
  return all.map((e) => (bulk(e) ? { ...e, created: e.modified } : e));
}

/** La date qui range `e` selon `basis`. */
export function dateOf(e: EntryView, basis: DateBasis = "arrival"): number {
  return basis === "modified" ? e.modified : arrival(e);
}

/** Extensions des téléchargements inachevés (Chrome, Edge, Firefox, Opera, Safari). */
const PARTIAL = new Set(["crdownload", "part", "partial", "download", "opdownload"]);

export function isPartial(e: EntryView): boolean {
  return !e.dir && PARTIAL.has(e.ext);
}

/** « Rapport (2).pdf » → « rapport.pdf » : la clé commune aux copies d'un même
 * nom, telles que les navigateurs les nomment. Les autres noms : en minuscules. */
export function versionKey(name: string): string {
  const m = /^(.*\S) \((\d{1,3})\)(\.[^.\s]+)?$/.exec(name);
  return (m ? m[1] + (m[3] ?? "") : name).toLowerCase();
}

/** Est-ce une copie numérotée (« x (1).pdf ») ? */
export function isNumberedCopy(name: string): boolean {
  return versionKey(name) !== name.toLowerCase();
}

// ---------------------------------------------------------------------------
// Périodes
// ---------------------------------------------------------------------------

/** Minuit, heure locale, `days` jours après (ou avant) `t`. Par le calendrier :
 * juste, même un jour de changement d'heure. */
function midnight(t: number, days = 0): number {
  const d = new Date(t);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days).getTime();
}

/** Les bornes du calendrier vues depuis `now` (la semaine commence le lundi). */
function bounds(now: number) {
  const today = midnight(now);
  const d = new Date(now);
  const weekday = (d.getDay() + 6) % 7; // lundi = 0
  const week = midnight(now, -weekday);
  return {
    today,
    yesterday: midnight(now, -1),
    week,
    lastWeek: midnight(week, -7),
    month: new Date(d.getFullYear(), d.getMonth(), 1).getTime(),
    lastMonth: new Date(d.getFullYear(), d.getMonth() - 1, 1).getTime(),
    year: new Date(d.getFullYear(), 0, 1).getTime(),
  };
}

export interface Period {
  key: string;
  label: string;
}

/** La période d'un fichier arrivé à `t` (mise en page `date`). Une date dans
 * le futur (horloge d'un autre appareil) compte pour aujourd'hui. */
export function period(t: number, now: number): Period {
  if (!t) return { key: "unknown", label: "Date inconnue" };
  const b = bounds(now);
  if (t >= b.today) return { key: "today", label: "Aujourd'hui" };
  if (t >= b.yesterday) return { key: "yesterday", label: "Hier" };
  if (t >= b.week) return { key: "week", label: "Plus tôt cette semaine" };
  if (t >= b.lastWeek) return { key: "lastWeek", label: "Semaine dernière" };
  if (t >= b.month) return { key: "month", label: "Plus tôt ce mois-ci" };
  if (t >= b.lastMonth) return { key: "lastMonth", label: "Le mois dernier" };
  if (t >= b.year) return { key: "year", label: "Plus tôt cette année" };
  const year = new Date(t).getFullYear();
  return { key: `y${year}`, label: String(year) };
}

/** Un repère de la frise (mise en page `journal`) : un grand texte, un petit
 * dessous, et si ses fichiers peuvent être repliés (« + 3 autres »). */
export interface Segment {
  key: string;
  big: string;
  small: string;
  foldable: boolean;
}

const weekdayFmt = new Intl.DateTimeFormat("fr-FR", { weekday: "short" });
const monthFmt = new Intl.DateTimeFormat("fr-FR", { month: "short" });
const dayMonthFmt = new Intl.DateTimeFormat("fr-FR", { day: "numeric", month: "short" });
const timeFmt = new Intl.DateTimeFormat("fr-FR", { hour: "2-digit", minute: "2-digit" });
const dayMonthYearFmt = new Intl.DateTimeFormat("fr-FR", { day: "numeric", month: "short", year: "numeric" });
const longDayFmt = new Intl.DateTimeFormat("fr-FR", { weekday: "short", day: "numeric", month: "short" });

/** Numéro de semaine ISO 8601 (semaine du jeudi). */
export function isoWeek(t: number): number {
  const local = new Date(t);
  const d = new Date(Date.UTC(local.getFullYear(), local.getMonth(), local.getDate()));
  // Le jeudi de la même semaine décide de l'année.
  d.setUTCDate(d.getUTCDate() + 4 - (d.getUTCDay() || 7));
  const yearStart = Date.UTC(d.getUTCFullYear(), 0, 1);
  return Math.ceil(((d.getTime() - yearStart) / DAY + 1) / 7);
}

/** Jours détaillés un par un dans la frise. */
const JOURNAL_DAYS = 14;
/** Puis des semaines, jusqu'à ce nombre de semaines avant celle-ci. */
const JOURNAL_WEEKS = 8;

export function segment(t: number, now: number): Segment {
  if (!t) return { key: "unknown", big: "?", small: "date inconnue", foldable: true };
  const b = bounds(now);
  const day = midnight(Math.min(t, now));
  if (day > midnight(now, -JOURNAL_DAYS)) {
    const d = new Date(day);
    const wd = weekdayFmt.format(d);
    const small = day === b.today ? `${wd} · aujourd'hui` : day === b.yesterday ? `${wd} · hier` : `${wd} · ${monthFmt.format(d)}`;
    return { key: `d${day}`, big: String(d.getDate()), small, foldable: false };
  }
  const weekday = (new Date(day).getDay() + 6) % 7;
  const monday = midnight(day, -weekday);
  if (monday >= midnight(b.week, -7 * JOURNAL_WEEKS)) {
    const sunday = midnight(monday, 6);
    const from = new Date(monday);
    const to = new Date(sunday);
    const small =
      from.getMonth() === to.getMonth()
        ? `${from.getDate()} – ${dayMonthFmt.format(to)}`
        : `${dayMonthFmt.format(from)} – ${dayMonthFmt.format(to)}`;
    return { key: `w${monday}`, big: `Sem. ${isoWeek(monday)}`, small, foldable: true };
  }
  const d = new Date(day);
  return { key: `m${d.getFullYear()}-${d.getMonth()}`, big: monthFmt.format(d), small: String(d.getFullYear()), foldable: true };
}

/** La date d'arrivée dans la colonne de la liste : « il y a 2 h », « hier
 * 14:13 », « ven. 27 nov. 18:50 », « 27 nov. 2024 ». */
export function arrivalLabel(t: number, now: number): string {
  if (!t) return "";
  const b = bounds(now);
  const d = new Date(t);
  if (t >= b.today || t > now) {
    const minutes = Math.max(0, Math.floor((now - t) / 60_000));
    if (minutes < 1) return "à l'instant";
    if (minutes < 60) return `il y a ${minutes} min`;
    return `il y a ${Math.floor(minutes / 60)} h`;
  }
  if (t >= b.yesterday) return `hier ${timeFmt.format(d)}`;
  if (t >= b.year) return `${longDayFmt.format(d)} ${timeFmt.format(d)}`;
  return dayMonthYearFmt.format(d);
}

/** Le petit texte devant un fichier de la frise : l'heure pour un jour, le jour
 * pour une semaine, la date pour un mois. */
export function journalStamp(t: number, seg: Segment): string {
  if (!t) return "";
  const d = new Date(t);
  if (seg.key.startsWith("d") || seg.key === "partial") return timeFmt.format(d);
  if (seg.key.startsWith("w")) return `${weekdayFmt.format(d)} ${d.getDate()}`;
  return dayMonthFmt.format(d);
}

// ---------------------------------------------------------------------------
// Mise en page
// ---------------------------------------------------------------------------

export type Row =
  /** En-tête d'un groupe (mise en page `date`, et les dossiers de la frise). */
  | { kind: "head"; key: string; label: string; count: number; bytes: number; collapsed: boolean }
  /** Un élément : `index` dans `Layout.entries`. */
  | {
      kind: "entry";
      index: number;
      /** Arrivé depuis la dernière visite du dossier. */
      fresh: boolean;
      /** Copies repliées sous celui-ci (« + 2 versions »), 0 sinon. */
      versions: number;
      /** La clé de ses copies (pour les déplier), vide sans copies. */
      versionKey: string;
      /** Une copie dépliée, montrée en retrait sous la plus récente. */
      version: boolean;
      /** Frise : le repère qui commence ici. */
      seg: Segment | null;
      /** Frise : l'heure, le jour ou la date devant le nom. */
      stamp: string;
      /** Téléchargement en cours : sa progression, si on la connaît. */
      progress: DownloadProgress | null;
    }
  /** Frise : « + N autres · X Mo — tout voir ». */
  | { kind: "more"; key: string; hidden: number; bytes: number }
  /** Le trait « dernière visite ». */
  | { kind: "mark"; at: number }
  /** Frise : une ligne vide sous un repère d'un seul fichier (place du petit texte). */
  | { kind: "pad" };

export interface Layout {
  /** Les éléments montrés, dans l'ordre de l'écran : la sélection, le curseur
   * et le clavier travaillent sur cette liste. */
  entries: EntryView[];
  rows: Row[];
}

export interface LayoutState {
  now: number;
  /** Groupes repliés (mise en page `date`). */
  collapsed: ReadonlySet<string>;
  /** Copies dépliées (clés de version) et repères de la frise dépliés. */
  expanded: ReadonlySet<string>;
  /** La visite précédente du dossier (ms), `null` si inconnue. */
  lastVisit: number | null;
  /** Téléchargements en cours (`pathKey` → progression). */
  progress?: ReadonlyMap<string, DownloadProgress>;
  /** La date qui range (jalon 23) ; l'arrivée par défaut. */
  basis?: DateBasis;
}

/** Les clés à ouvrir pour que `e` soit visible : son groupe (à déplier), ses
 * copies et son repère de la frise (à déplier). Pour sélectionner un fichier
 * qui était replié (après un renommage, « Montrer dans le dossier »). */
export function keysOf(
  e: EntryView,
  mode: GroupMode,
  now: number,
  progress?: ReadonlyMap<string, DownloadProgress>,
  basis: DateBasis = "arrival",
): { group: string; version: string; seg: string } {
  const t = dateOf(e, basis);
  const group = e.dir ? "dirs" : inProgress(e, progress) ? "partial" : mode === "journal" ? segment(t, now).key : period(t, now).key;
  return { group, version: e.dir ? "" : versionKey(e.name), seg: `seg:${group}` };
}

/** Au-delà, un repère repliable de la frise montre ses premiers fichiers seulement. */
const JOURNAL_FOLD = 5;
const JOURNAL_SHOWN = 4;

interface Group {
  key: string;
  label: string;
  seg: Segment | null;
  items: EntryView[];
}

const byDate = (basis: DateBasis) => (a: EntryView, b: EntryView) =>
  dateOf(b, basis) - dateOf(a, basis) || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
const byArrival = byDate("arrival");

export function layout(listed: readonly EntryView[], mode: GroupMode, st: LayoutState): Layout {
  const all = settleArrivals(listed);
  const basis = st.basis ?? "arrival";
  const when = (e: EntryView) => dateOf(e, basis);
  const byArrival = byDate(basis);
  const partial: EntryView[] = [];
  const dirs: EntryView[] = [];
  const files: EntryView[] = [];
  for (const e of all) (e.dir ? dirs : inProgress(e, st.progress) ? partial : files).push(e);

  // Copies d'un même nom : la plus récente les représente.
  const families = new Map<string, EntryView[]>();
  for (const f of files) {
    const k = versionKey(f.name);
    const list = families.get(k);
    if (list) list.push(f);
    else families.set(k, [f]);
  }
  const copiesOf = new Map<string, EntryView[]>();
  const shown: EntryView[] = [];
  for (const list of families.values()) {
    list.sort(byArrival);
    shown.push(list[0]);
    if (list.length > 1) copiesOf.set(list[0].path, list.slice(1));
  }
  shown.sort(byArrival);
  partial.sort(byArrival);
  dirs.sort(byArrival);

  // Les groupes, dans l'ordre de l'écran.
  const groups: Group[] = [];
  if (partial.length) {
    groups.push({ key: "partial", label: "En cours", seg: { key: "partial", big: "…", small: "en cours", foldable: false }, items: partial });
  }
  for (const f of shown) {
    const t = when(f);
    const seg = mode === "journal" ? segment(t, st.now) : null;
    const p = seg ? { key: seg.key, label: seg.big } : period(t, st.now);
    const last = groups[groups.length - 1];
    if (last && last.key === p.key) last.items.push(f);
    else groups.push({ key: p.key, label: p.label, seg, items: [f] });
  }
  if (dirs.length) groups.push({ key: "dirs", label: "Dossiers", seg: null, items: dirs });

  const fresh = (e: EntryView) => st.lastVisit !== null && when(e) > st.lastVisit;
  const entries: EntryView[] = [];
  const rows: Row[] = [];
  const familyKey = (e: EntryView) => (copiesOf.has(e.path) ? versionKey(e.name) : "");
  const entryRow = (e: EntryView, seg: Segment | null, stampSeg: Segment | null, version = false): Row => {
    entries.push(e);
    const copies = version ? 0 : (copiesOf.get(e.path)?.length ?? 0);
    return {
      kind: "entry",
      index: entries.length - 1,
      fresh: fresh(e),
      versions: copies,
      versionKey: version ? "" : familyKey(e),
      version,
      seg,
      stamp: stampSeg ? journalStamp(when(e), stampSeg) : "",
      progress: st.progress?.get(pathKey(e.path)) ?? null,
    };
  };
  const pushWithCopies = (e: EntryView, seg: Segment | null, stampSeg: Segment | null) => {
    rows.push(entryRow(e, seg, stampSeg));
    const copies = copiesOf.get(e.path);
    if (copies && st.expanded.has(versionKey(e.name))) for (const c of copies) rows.push(entryRow(c, null, stampSeg, true));
  };
  const weight = (items: EntryView[]) => {
    let count = 0;
    let bytes = 0;
    for (const e of items) {
      count++;
      bytes += e.size;
      for (const c of copiesOf.get(e.path) ?? []) {
        count++;
        bytes += c.size;
      }
    }
    return { count, bytes };
  };

  // Le trait « dernière visite » : entre le dernier fichier arrivé depuis et
  // le premier déjà vu (téléchargements en cours et dossiers à part).
  let seenFresh = false;
  let marked = st.lastVisit === null;
  const markBefore = (e: EntryView): boolean => {
    if (marked || e.dir || inProgress(e, st.progress)) return false;
    if (fresh(e)) {
      seenFresh = true;
      return false;
    }
    marked = true;
    return seenFresh;
  };

  for (const g of groups) {
    const journal = mode === "journal" && g.seg !== null;
    if (!journal) {
      const { count, bytes } = weight(g.items);
      const collapsed = st.collapsed.has(g.key);
      // Le trait tombe au début du groupe : il passe avant son en-tête.
      if (mode === "date" && g.items.length && markBefore(g.items[0])) rows.push({ kind: "mark", at: st.lastVisit! });
      rows.push({ kind: "head", key: g.key, label: g.label, count, bytes, collapsed });
      if (collapsed) {
        // Replié : le trait, s'il tombe dans ce groupe, attend le suivant.
        if (mode === "date") for (const e of g.items.slice(1)) if (markBefore(e)) rows.push({ kind: "mark", at: st.lastVisit! });
        continue;
      }
      g.items.forEach((e, i) => {
        if (mode === "date" && i > 0 && markBefore(e)) rows.push({ kind: "mark", at: st.lastVisit! });
        pushWithCopies(e, null, null);
      });
      continue;
    }
    const seg = g.seg!;
    const folded = seg.foldable && g.items.length > JOURNAL_FOLD && !st.expanded.has(`seg:${g.key}`);
    const visible = folded ? g.items.slice(0, JOURNAL_SHOWN) : g.items;
    const before = rows.length;
    visible.forEach((e, i) => pushWithCopies(e, i === 0 ? seg : null, seg));
    if (folded) {
      const rest = weight(g.items.slice(JOURNAL_SHOWN));
      rows.push({ kind: "more", key: `seg:${g.key}`, hidden: rest.count, bytes: rest.bytes });
    } else if (rows.length - before === 1) {
      rows.push({ kind: "pad" });
    }
  }
  return { entries, rows };
}

// ---------------------------------------------------------------------------
// La carte « Téléchargements » de l'accueil
// ---------------------------------------------------------------------------

/** Les installeurs : à jeter une fois lancés. */
const INSTALLERS = new Set(["exe", "msi", "msix", "msixbundle", "appx", "appxbundle"]);
/** Un installeur arrivé depuis plus longtemps est proposé au nettoyage. */
export const OLD_INSTALLER_DAYS = 7;

export interface DownloadsSummary {
  /** Téléchargements en cours. */
  partial: EntryView[];
  /** Les derniers arrivés (copies repliées), au plus `count`. */
  recent: Array<{ entry: EntryView; fresh: boolean; versions: number }>;
  /** Fichiers arrivés depuis la dernière visite. */
  fresh: number;
  /** Installeurs de plus d'une semaine. */
  installers: EntryView[];
  /** Copies numérotées plus anciennes qu'une autre du même nom. */
  copies: EntryView[];
}

export function downloadsSummary(listed: readonly EntryView[], lastVisit: number | null, now: number, count = 5, progress?: ReadonlyMap<string, DownloadProgress>): DownloadsSummary {
  const all = settleArrivals(listed);
  const l = layout(all, "date", { now, collapsed: new Set(), expanded: new Set(), lastVisit, progress });
  const recent: DownloadsSummary["recent"] = [];
  for (const r of l.rows) {
    if (recent.length >= count) break;
    if (r.kind !== "entry") continue;
    const e = l.entries[r.index];
    if (e.dir || inProgress(e, progress)) continue;
    recent.push({ entry: e, fresh: r.fresh, versions: r.versions });
  }
  const files = all.filter((e) => !e.dir && !inProgress(e, progress));
  const fresh = lastVisit === null ? 0 : files.filter((e) => arrival(e) > lastVisit).length;
  const installers = files.filter((e) => INSTALLERS.has(e.ext) && arrival(e) > 0 && now - arrival(e) > OLD_INSTALLER_DAYS * DAY);
  // Les copies : toutes celles d'une famille sauf la plus récente.
  const families = new Map<string, EntryView[]>();
  for (const f of files) {
    const k = versionKey(f.name);
    families.set(k, [...(families.get(k) ?? []), f]);
  }
  const copies = [...families.values()].filter((list) => list.length > 1).flatMap((list) => [...list].sort(byArrival).slice(1));
  return { partial: all.filter((e) => inProgress(e, progress)).sort(byArrival), recent, fresh, installers, copies };
}
