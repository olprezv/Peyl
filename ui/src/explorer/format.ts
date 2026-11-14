// Mise en forme des tailles, dates et types pour l'explorateur.
import type { EntryView, IndexStateName } from "../api";

const number = new Intl.NumberFormat("fr-FR", { maximumFractionDigits: 1 });

/** « 12 octets », « 3,4 Ko », « 1,2 Go » (unités de 1 024, comme Windows). */
export function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} octet${bytes > 1 ? "s" : ""}`;
  const units = ["Ko", "Mo", "Go", "To"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${number.format(value)} ${units[unit]}`;
}

const day = new Intl.DateTimeFormat("fr-FR", { day: "numeric", month: "short", year: "numeric" });
const time = new Intl.DateTimeFormat("fr-FR", { hour: "2-digit", minute: "2-digit" });
const full = new Intl.DateTimeFormat("fr-FR", { dateStyle: "full", timeStyle: "medium" });

/** « aujourd'hui 14:05 », « hier 09:12 », « 3 mars 2025 ». */
export function date(ms: number): string {
  if (!ms) return "";
  const d = new Date(ms);
  const today = new Date();
  const start = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime();
  if (ms >= start) return `aujourd'hui ${time.format(d)}`;
  if (ms >= start - 86_400_000) return `hier ${time.format(d)}`;
  return day.format(d);
}

export function fullDate(ms: number): string {
  return ms ? full.format(new Date(ms)) : "inconnue";
}

const medium = new Intl.DateTimeFormat("fr-FR", { dateStyle: "medium", timeStyle: "short" });

/** « 3 mars 2025, 14:05 » : la date du cartouche de l'aperçu. */
export function stamp(ms: number): string {
  return ms ? medium.format(new Date(ms)) : "inconnue";
}

const KINDS: Record<string, string> = {
  pdf: "Document PDF",
  docx: "Document Word",
  docm: "Document Word",
  doc: "Document Word ancien",
  pptx: "Présentation PowerPoint",
  pptm: "Présentation PowerPoint",
  xlsx: "Classeur Excel",
  txt: "Texte",
  md: "Markdown",
  png: "Image PNG",
  jpg: "Image JPEG",
  jpeg: "Image JPEG",
  gif: "Image GIF",
  webp: "Image WebP",
  zip: "Archive ZIP",
  exe: "Application",
  rs: "Source Rust",
  py: "Source Python",
  ts: "Source TypeScript",
  js: "Source JavaScript",
  c: "Source C",
  cpp: "Source C++",
  java: "Source Java",
  html: "Page HTML",
  csv: "Données CSV",
  json: "Données JSON",
  tex: "Source LaTeX",
};

export function kind(entry: EntryView): string {
  if (entry.dir) return entry.link ? "Lien vers un dossier" : "Dossier";
  const known = KINDS[entry.ext];
  if (known) return known;
  return entry.ext ? `Fichier ${entry.ext.toUpperCase()}` : "Fichier";
}

/** Ce que l'index sait d'une entrée, en une phrase courte. */
export function indexLabel(state: IndexStateName, reason: string | null): string {
  switch (state) {
    case "indexed":
      return "contenu cherchable";
    case "pending":
      return "en attente d'indexation";
    case "failed":
      return `illisible${reason ? ` : ${reason}` : ""}`;
    case "unsupported":
      return "format non lu par la recherche";
    case "excluded":
      return "exclu de la recherche";
    case "inside":
      return "dans un dossier indexé";
    case "outside":
      return "hors des dossiers indexés";
  }
}
