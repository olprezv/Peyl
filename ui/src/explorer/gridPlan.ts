// Jalon 23 : la place des tuiles d'une grille groupée par date. Module pur
// (testé par `npm test`, tests/gridPlan.test.ts) : la grille (Grid.vue) ne
// fait que dessiner ce qu'il calcule.
//
// Les en-têtes des groupes et le trait « dernière visite » prennent toute la
// largeur ; chaque groupe commence sur une rangée de tuiles à lui, et sa
// dernière rangée peut être incomplète. Les flèches haut et bas ne peuvent
// donc plus ajouter ou retirer un nombre de colonnes : `vertical` cherche la
// tuile de la rangée voulue, à la même colonne autant que possible.
import type { Layout, Row } from "./groups";

export type EntryRow = Extract<Row, { kind: "entry" }>;

export interface Band {
  row: Exclude<Row, EntryRow>;
  y: number;
}

export interface Placed {
  x: number;
  y: number;
  /** Sa rangée de tuiles (numérotée sur toute la grille). */
  line: number;
  row: EntryRow;
}

export interface GridPlan {
  /** Une par élément de `layout.entries`, dans le même ordre (`y` croissant). */
  tiles: Placed[];
  bands: Band[];
  /** Pour chaque rangée de tuiles : la première et la dernière. */
  lines: Array<{ first: number; last: number }>;
  height: number;
}

export interface GridDims {
  columns: number;
  tileWidth: number;
  gap: number;
  /** Hauteur d'une rangée de tuiles, écart compris. */
  step: number;
  pad: number;
  head: number;
  mark: number;
}

export function planGrid(layout: Layout, d: GridDims): GridPlan {
  const tiles: Placed[] = new Array(layout.entries.length);
  const bands: Band[] = [];
  const lines: GridPlan["lines"] = [];
  let y = d.pad;
  let col = 0;
  const close = () => {
    if (col > 0) {
      y += d.step;
      col = 0;
    }
  };
  for (const row of layout.rows) {
    if (row.kind === "entry") {
      if (col === 0) lines.push({ first: row.index, last: row.index });
      lines[lines.length - 1].last = row.index;
      tiles[row.index] = { x: d.pad + col * (d.tileWidth + d.gap), y, line: lines.length - 1, row };
      if (++col === d.columns) close();
    } else if (row.kind === "head" || row.kind === "mark") {
      close();
      bands.push({ row, y });
      y += row.kind === "head" ? d.head : d.mark;
    }
    // `more` et `pad` n'existent que dans la frise (vue « Journal »).
  }
  close();
  return { tiles, bands, lines, height: y + d.pad - d.gap };
}

/** La tuile `delta` rangées plus bas (plus haut si négatif), à la même
 * colonne autant que possible. */
export function vertical(plan: GridPlan, index: number, delta: number): number {
  const t = plan.tiles[index];
  if (!t) return index;
  const target = Math.max(0, Math.min(plan.lines.length - 1, t.line + delta));
  const line = plan.lines[target];
  return Math.min(line.first + (index - plan.lines[t.line].first), line.last);
}

/** Le premier élément de `list` (trié par `y`) dont le bas (`y + size`)
 * descend sous `top`. */
export function firstBelow(list: ReadonlyArray<{ y: number }>, top: number, size: number): number {
  let lo = 0;
  let hi = list.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (list[mid].y + size < top) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}
