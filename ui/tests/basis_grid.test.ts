// Jalon 23 : « Par date » selon la modification (groups.ts, `basis`), et la
// place des tuiles d'une grille groupée (gridPlan.ts).
import assert from "node:assert/strict";
import { test } from "node:test";
import type { EntryView } from "../src/api.ts";
import { planGrid, vertical, firstBelow } from "../src/explorer/gridPlan.ts";
import { dateOf, keysOf, layout } from "../src/explorer/groups.ts";

/** Mercredi 2 décembre 2026, 15 h. */
const NOW = new Date(2026, 11, 2, 15, 0).getTime();
const at = (m: number, d: number, h = 12, y = 2026) => new Date(y, m, d, h, 0).getTime();

function file(name: string, created: number, modified: number): EntryView {
  const ext = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
  return {
    name,
    path: `C:\Cours\${name}`,
    dir: false,
    size: 100,
    modified,
    created,
    ext,
    hidden: false,
    system: false,
    link: false,
    valid: true,
    index: { state: "outside", reason: null },
    icon: `.${ext}`,
  };
}

const st = (basis?: "arrival" | "modified", lastVisit: number | null = null) => ({
  now: NOW,
  collapsed: new Set<string>(),
  expanded: new Set<string>(),
  lastVisit,
  basis,
});
const heads = (l: ReturnType<typeof layout>) => l.rows.filter((r) => r.kind === "head").map((r) => (r.kind === "head" ? r.key : ""));

// Un cours copié aujourd'hui d'une clé : arrivé aujourd'hui, modifié en 2024.
const copied = file("td1.pdf", at(11, 2, 10), at(2, 5, 12, 2024));
const edited = file("notes.md", at(0, 10), at(11, 1, 18)); // arrivé en janvier, modifié hier

test("la date qui range : arrivée (défaut) ou modification", () => {
  assert.equal(dateOf(copied), copied.created);
  assert.equal(dateOf(copied, "arrival"), copied.created);
  assert.equal(dateOf(copied, "modified"), copied.modified);
  const byArrival = layout([copied, edited], "date", st());
  assert.deepEqual(heads(byArrival), ["today", "year"]);
  assert.deepEqual(byArrival.entries.map((e) => e.name), ["td1.pdf", "notes.md"]);
  const byChange = layout([copied, edited], "date", st("modified"));
  assert.deepEqual(heads(byChange), ["yesterday", "y2024"]);
  assert.deepEqual(byChange.entries.map((e) => e.name), ["notes.md", "td1.pdf"]);
});

test("nouveaux et trait selon la date choisie", () => {
  const visit = at(11, 1, 12); // hier midi
  const arrivals = layout([copied, edited], "date", st("arrival", visit));
  const fresh = (l: ReturnType<typeof layout>) =>
    l.rows.flatMap((r) => (r.kind === "entry" && r.fresh ? [l.entries[r.index].name] : []));
  assert.deepEqual(fresh(arrivals), ["td1.pdf"]);
  const changes = layout([copied, edited], "date", st("modified", visit));
  assert.deepEqual(fresh(changes), ["notes.md"]);
  assert.ok(changes.rows.some((r) => r.kind === "mark"));
});

test("keysOf suit la date choisie (pour déplier le bon groupe)", () => {
  assert.equal(keysOf(copied, "date", NOW).group, "today");
  assert.equal(keysOf(copied, "date", NOW, undefined, "modified").group, "y2024");
});

const DIMS = { columns: 3, tileWidth: 100, gap: 10, step: 160, pad: 16, head: 36, mark: 26 };

/** Deux groupes : 4 fichiers aujourd'hui (une rangée pleine, une de 1), 2 hier. */
function twoGroups() {
  const files = [
    ...["a", "b", "c", "d"].map((n, i) => file(`${n}.pdf`, at(11, 2, 14 - i), 0)),
    ...["e", "f"].map((n, i) => file(`${n}.pdf`, at(11, 1, 14 - i), 0)),
  ];
  return layout(files, "date", st());
}

test("grille groupée : en-têtes pleine largeur, chaque groupe sur ses rangées", () => {
  const l = twoGroups();
  const p = planGrid(l, DIMS);
  assert.equal(p.bands.length, 2);
  assert.equal(p.bands[0].y, 16);
  // Aujourd'hui : a b c / d ; puis l'en-tête d'Hier ; puis e f.
  assert.deepEqual(p.lines, [
    { first: 0, last: 2 },
    { first: 3, last: 3 },
    { first: 4, last: 5 },
  ]);
  const ys = p.tiles.map((t) => t.y);
  assert.deepEqual(ys, [52, 52, 52, 212, 408, 408]);
  assert.equal(p.bands[1].y, 372, "l'en-tête d'Hier sous la rangée incomplète");
  assert.deepEqual(p.tiles.map((t) => t.x), [16, 126, 236, 16, 16, 126]);
  assert.equal(p.height, 408 + 160 + 16 - 10);
});

test("grille groupée : flèches haut et bas sur des rangées inégales", () => {
  const p = planGrid(twoGroups(), DIMS);
  assert.equal(vertical(p, 2, 1), 3, "c (3e colonne) → d, seule tuile de la rangée");
  assert.equal(vertical(p, 3, 1), 4, "d → e");
  assert.equal(vertical(p, 5, -1), 3, "f (2e colonne) → d");
  assert.equal(vertical(p, 4, -1), 3);
  assert.equal(vertical(p, 3, -1), 0, "d → a (même colonne)");
  assert.equal(vertical(p, 1, -1), 1, "première rangée : on reste");
  assert.equal(vertical(p, 5, 3), 5, "dernière rangée : on reste");
  assert.equal(vertical(p, 0, 3), 4, "Page bas : trois rangées plus bas, bornée");
});

test("grille groupée : un groupe replié n'a pas de rangée", () => {
  const files = ["a", "b"].map((n, i) => file(`${n}.pdf`, at(11, 2, 14 - i), 0));
  const l = layout([...files, file("e.pdf", at(11, 1), 0)], "date", { ...st(), collapsed: new Set(["today"]) });
  const p = planGrid(l, DIMS);
  assert.equal(p.lines.length, 1);
  assert.equal(p.bands.length, 2);
  assert.equal(p.bands[1].y, 16 + 36);
});

test("firstBelow : recherche dichotomique sur y", () => {
  const list = [{ y: 0 }, { y: 100 }, { y: 200 }, { y: 300 }];
  assert.equal(firstBelow(list, 0, 50), 0);
  assert.equal(firstBelow(list, 160, 50), 2);
  assert.equal(firstBelow(list, 1000, 50), 4);
});
