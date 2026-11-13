// Glisser-déposer dans l'explorateur (jalon 11). Les chemins voyagent dans un
// type MIME à nous : un fichier glissé depuis une autre application n'a pas
// de chemin dans une page web, il est donc refusé (pas de dépôt possible).
import type { TransferMode } from "../api";

const MIME = "application/x-indexfiles-paths";

/** Les chemins du glisser en cours (le contenu de `dataTransfer` n'est
 * lisible qu'au dépôt ; il faut le lecteur source dès le survol). */
let dragging: string[] = [];

/** Début d'un glisser : les chemins emportés. */
export function start(e: DragEvent, paths: string[]) {
  if (!e.dataTransfer || paths.length === 0) return;
  dragging = paths;
  e.dataTransfer.setData(MIME, JSON.stringify(paths));
  // Un texte aussi : déposer dans un éditeur donne les chemins.
  e.dataTransfer.setData("text/plain", paths.join("\r\n"));
  e.dataTransfer.effectAllowed = "copyMove";
}

export function end() {
  dragging = [];
}

/** Le glisser vient-il de l'explorateur ? */
export function ours(e: DragEvent): boolean {
  return !!e.dataTransfer && [...e.dataTransfer.types].includes(MIME);
}

function drive(path: string): string {
  return path.slice(0, 2).toUpperCase();
}

/** Comme l'Explorateur : Ctrl copie, Maj déplace ; sinon déplacer sur le
 * même lecteur, copier vers un autre. */
export function mode(e: { ctrlKey: boolean; shiftKey: boolean }, sources: string[], dest: string): TransferMode {
  if (e.ctrlKey) return "copy";
  if (e.shiftKey) return "move";
  return sources.length > 0 && drive(sources[0]) === drive(dest) ? "move" : "copy";
}

/** Pendant le survol de `dest` : accepte le dépôt et montre l'effet. Refuse
 * un dossier glissé sur lui-même. */
export function over(e: DragEvent, dest: string): boolean {
  if (!ours(e)) return false;
  if (dragging.some((p) => p.toLowerCase() === dest.toLowerCase())) return false;
  e.preventDefault();
  if (e.dataTransfer) e.dataTransfer.dropEffect = mode(e, dragging, dest);
  return true;
}

/** Au dépôt : les chemins emportés. */
export function read(e: DragEvent): string[] {
  try {
    const paths = JSON.parse(e.dataTransfer?.getData(MIME) ?? "[]");
    return Array.isArray(paths) ? paths.filter((p): p is string => typeof p === "string") : [];
  } catch {
    return [];
  }
}
