// Les favoris de l'explorateur (jalon 25) : la logique sans Vue, testée par
// `npm test` (tests/favorites.test.ts). La liste est enregistrée en entier
// par l'application (`favoris.json`) ; ces fonctions donnent la suivante.

/** Clé de comparaison : Windows ignore la casse et la barre finale (sauf `C:\`). */
export function key(path: string): string {
  const p = path.toLowerCase();
  const trimmed = p.replace(/[\\/]+$/, "");
  return trimmed.endsWith(":") ? p : trimmed;
}

export function has(paths: string[], path: string): boolean {
  const k = key(path);
  return paths.some((p) => key(p) === k);
}

/** Ajoute à la fin, ou retire s'il y est déjà. */
export function toggle(paths: string[], path: string): string[] {
  const k = key(path);
  return has(paths, path) ? paths.filter((p) => key(p) !== k) : [...paths, path];
}

/** Déplace le favori `from` à la place `to` (glisser-déposer dans la liste). */
export function move(paths: string[], from: number, to: number): string[] {
  if (from === to || from < 0 || from >= paths.length) return paths;
  const next = [...paths];
  const [item] = next.splice(from, 1);
  next.splice(Math.max(0, Math.min(to, next.length)), 0, item);
  return next;
}

/** Le favori lancé par Ctrl+1 à Ctrl+9, ou `null`. */
export function byDigit(paths: string[], digit: string): string | null {
  const n = Number(digit);
  return Number.isInteger(n) && n >= 1 && n <= 9 ? (paths[n - 1] ?? null) : null;
}

/** La couleur d'un favori : celle du dossier de cours qui le contient (le
 * plus proche), sinon `null` (couleur neutre). */
export function colorOf(path: string, courses: Array<{ path: string; color: string }>): string | null {
  const here = key(path);
  let best: { path: string; color: string } | null = null;
  for (const c of courses) {
    const p = key(c.path);
    const inside = here === p || here.startsWith(p.endsWith("\\") ? p : `${p}\\`);
    if (inside && (!best || p.length > key(best.path).length)) best = c;
  }
  return best?.color ?? null;
}
