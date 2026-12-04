// Jalon 22 : le regroupement par date (src/explorer/groups.ts).
// `npm test` (node --test, qui lit le TypeScript directement : aucune dépendance).
// Les dates sont construites en heure locale : les tests valent dans tout fuseau.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { DownloadProgress, EntryView } from "../src/api.ts";
import { arrival, arrivalLabel, BULK_MIN, downloadsSummary, settleArrivals, inProgress, isoWeek, layout, pathKey, period, progressLabel, progressRatio, remaining, segment, versionKey, type Row } from "../src/explorer/groups.ts";

/** Mercredi 2 décembre 2026, 15 h. */
const NOW = new Date(2026, 11, 2, 15, 0).getTime();
const at = (m: number, d: number, h = 12, y = 2026) => new Date(y, m, d, h, 0).getTime();

function file(name: string, created: number, size = 100, more: Partial<EntryView> = {}): EntryView {
  const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1).toLowerCase() : "";
  return {
    name,
    path: `C:\\DL\\${name}`,
    dir: false,
    size,
    modified: created,
    created,
    ext,
    hidden: false,
    system: false,
    link: false,
    valid: true,
    index: { state: "outside", reason: null },
    icon: `.${ext}`,
    ...more,
  };
}
const dir = (name: string, created: number) => file(name, created, 0, { dir: true, ext: "", icon: "dir" });

const state = (more: Partial<{ collapsed: Set<string>; expanded: Set<string>; lastVisit: number | null }> = {}) => ({
  now: NOW,
  collapsed: more.collapsed ?? new Set<string>(),
  expanded: more.expanded ?? new Set<string>(),
  lastVisit: more.lastVisit ?? null,
});

const heads = (rows: Row[]) => rows.filter((r) => r.kind === "head").map((r) => (r.kind === "head" ? r.label : ""));
const names = (l: { entries: EntryView[] }) => l.entries.map((e) => e.name);

test("arrivée : création, sinon modification", () => {
  assert.equal(arrival(file("a", 5)), 5);
  assert.equal(arrival(file("a", 0, 1, { modified: 7 })), 7);
});

test("périodes, du lundi au dimanche", () => {
  assert.equal(period(at(11, 2, 9), NOW).key, "today");
  assert.equal(period(at(11, 3, 9), NOW).key, "today", "le futur compte pour aujourd'hui");
  assert.equal(period(at(11, 1, 23), NOW).key, "yesterday");
  assert.equal(period(at(10, 30, 8), NOW).key, "week", "lundi 30 novembre");
  assert.equal(period(at(10, 29, 22), NOW).key, "lastWeek", "dimanche 29");
  assert.equal(period(at(10, 23, 1), NOW).key, "lastWeek", "lundi 23");
  assert.equal(period(at(10, 22, 23), NOW).key, "lastMonth", "avant la semaine dernière, en novembre");
  assert.equal(period(at(9, 31), NOW).key, "year");
  assert.equal(period(at(5, 1, 12, 2024), NOW).label, "2024");
  assert.equal(period(0, NOW).key, "unknown");
  // Un lundi : hier (dimanche) est dans la semaine dernière, mais « Hier » l'emporte.
  const monday = new Date(2026, 10, 30, 10).getTime();
  assert.equal(period(at(10, 29), monday).key, "yesterday");
  // Le 3 du mois, « Plus tôt ce mois-ci » n'existe pas avant la semaine dernière.
  assert.equal(period(at(11, 1), new Date(2026, 11, 20).getTime()).key, "month");
});

test("copies d'un même nom", () => {
  assert.equal(versionKey("Rapport (2).pdf"), "rapport.pdf");
  assert.equal(versionKey("Rapport.pdf"), "rapport.pdf");
  assert.equal(versionKey("Healthcare_in_Montreal (3).pptx"), "healthcare_in_montreal.pptx");
  assert.equal(versionKey("archive (1)"), "archive");
  assert.equal(versionKey("Chapitre (2024).pdf"), "chapitre (2024).pdf", "une année n'est pas une copie");
  assert.equal(versionKey("(1).pdf"), "(1).pdf");
});

test("semaines ISO", () => {
  assert.equal(isoWeek(at(10, 23)), 48);
  assert.equal(isoWeek(at(11, 2)), 49);
  assert.equal(isoWeek(at(0, 1)), 1, "jeudi 1er janvier 2026");
  assert.equal(isoWeek(new Date(2027, 0, 1).getTime()), 53, "vendredi 1er janvier 2027 : semaine 53 de 2026");
});

test("libellés d'arrivée", () => {
  assert.equal(arrivalLabel(NOW - 30_000, NOW), "à l'instant");
  assert.equal(arrivalLabel(NOW - 5 * 60_000, NOW), "il y a 5 min");
  assert.equal(arrivalLabel(NOW - 2 * 3_600_000, NOW), "il y a 2 h");
  assert.match(arrivalLabel(at(11, 1, 14), NOW), /^hier 14:00$/);
  assert.match(arrivalLabel(at(10, 27, 18), NOW), /^ven\. 27 nov\. 18:00$/);
  assert.equal(arrivalLabel(at(10, 27, 18, 2024), NOW), "27 nov. 2024");
  assert.equal(arrivalLabel(0, NOW), "");
});

test("mise en page par date : en cours en tête, dossiers en bas, groupes vides absents", () => {
  const all = [
    dir("TP5", at(10, 26)),
    file("vieux.pdf", at(3, 1, 12, 2025)),
    file("ce-matin.pdf", at(11, 2, 9)),
    file("hier.pdf", at(11, 1)),
    file("film.mkv.crdownload", at(11, 2, 14)),
    file("semaine-derniere.docx", at(10, 25)),
  ];
  const l = layout(all, "date", state());
  assert.deepEqual(heads(l.rows), ["En cours", "Aujourd'hui", "Hier", "Semaine dernière", "2025", "Dossiers"]);
  assert.deepEqual(names(l), ["film.mkv.crdownload", "ce-matin.pdf", "hier.pdf", "semaine-derniere.docx", "vieux.pdf", "TP5"]);
  // Chaque ligne d'élément renvoie à sa place dans `entries`, dans l'ordre.
  const indexes = l.rows.flatMap((r) => (r.kind === "entry" ? [r.index] : []));
  assert.deepEqual(indexes, [0, 1, 2, 3, 4, 5]);
});

test("groupe replié : ses fichiers ne sont plus dans la liste (ni au clavier)", () => {
  const all = [file("a.pdf", at(11, 2, 9)), file("b.pdf", at(11, 1)), file("c.pdf", at(11, 1, 8))];
  const l = layout(all, "date", state({ collapsed: new Set(["yesterday"]) }));
  assert.deepEqual(names(l), ["a.pdf"]);
  const head = l.rows.find((r) => r.kind === "head" && r.key === "yesterday");
  assert.ok(head && head.kind === "head" && head.collapsed && head.count === 2 && head.bytes === 200);
});

test("copies repliées sous la plus récente, puis dépliées", () => {
  const all = [
    file("Pres.pptx", at(10, 27), 10),
    file("Pres (1).pptx", at(10, 29), 20),
    file("Pres (2).pptx", at(10, 30), 30),
    file("autre.pdf", at(11, 1)),
  ];
  const folded = layout(all, "date", state());
  assert.deepEqual(names(folded), ["autre.pdf", "Pres (2).pptx"]);
  const rep = folded.rows.find((r) => r.kind === "entry" && r.versions > 0);
  assert.ok(rep && rep.kind === "entry" && rep.versions === 2 && rep.versionKey === "pres.pptx");
  const week = folded.rows.find((r) => r.kind === "head" && r.key === "week");
  assert.ok(week && week.kind === "head" && week.count === 3 && week.bytes === 60, "le groupe compte les copies");
  const open = layout(all, "date", state({ expanded: new Set(["pres.pptx"]) }));
  assert.deepEqual(names(open), ["autre.pdf", "Pres (2).pptx", "Pres (1).pptx", "Pres.pptx"]);
  assert.equal(open.rows.filter((r) => r.kind === "entry" && r.version).length, 2);
});

test("trait « dernière visite »", () => {
  const visit = at(11, 1, 18);
  const all = [file("nouveau.pdf", at(11, 2, 9)), file("vu.pdf", at(11, 1, 14)), file("ancien.pdf", at(10, 3))];
  const l = layout(all, "date", state({ lastVisit: visit }));
  const kinds = l.rows.map((r) => (r.kind === "head" ? `#${r.key}` : r.kind === "entry" ? l.entries[r.index].name : r.kind));
  assert.deepEqual(kinds, ["#today", "nouveau.pdf", "mark", "#yesterday", "vu.pdf", "#lastMonth", "ancien.pdf"]);
  assert.ok(l.rows.some((r) => r.kind === "entry" && r.fresh && l.entries[r.index].name === "nouveau.pdf"));
  // Au milieu d'un groupe.
  const mid = layout([file("x.pdf", at(11, 2, 14)), file("y.pdf", at(11, 2, 9))], "date", state({ lastVisit: at(11, 2, 12) }));
  assert.deepEqual(mid.rows.map((r) => r.kind), ["head", "entry", "mark", "entry"]);
  // Rien de nouveau, ou tout nouveau, ou pas de visite connue : pas de trait.
  for (const lastVisit of [at(11, 2, 14), at(0, 1), null]) {
    assert.ok(!layout(all, "date", state({ lastVisit })).rows.some((r) => r.kind === "mark"), String(lastVisit));
  }
});

test("frise : un repère par jour, puis par semaine repliable, puis par mois", () => {
  assert.equal(segment(at(11, 2, 9), NOW).small, "mer. · aujourd'hui");
  assert.equal(segment(at(11, 1), NOW).small, "mar. · hier");
  assert.equal(segment(at(10, 30), NOW).big, "30");
  assert.equal(segment(at(10, 19), NOW).key.startsWith("d"), true, "13 jours avant : encore un jour");
  const week = segment(at(10, 10), NOW);
  assert.equal(week.big, "Sem. 46");
  assert.equal(week.small, "9 – 15 nov.");
  assert.ok(week.foldable);
  assert.equal(segment(at(5, 10), NOW).big, "juin");
  const many = Array.from({ length: 7 }, (_, i) => file(`f${i}.pdf`, at(10, 10, 8 + i)));
  const l = layout([file("seul.pdf", at(11, 2, 9)), ...many], "journal", state());
  assert.deepEqual(l.rows.map((r) => r.kind), ["entry", "pad", "entry", "entry", "entry", "entry", "more"]);
  const more = l.rows.at(-1)!;
  assert.ok(more.kind === "more" && more.hidden === 3);
  const first = l.rows[0];
  assert.ok(first.kind === "entry" && first.seg?.big === "2" && first.stamp === "09:00");
  const open = layout(many, "journal", state({ expanded: new Set([more.kind === "more" ? more.key : ""]) }));
  assert.equal(open.entries.length, 7);
  assert.ok(!open.rows.some((r) => r.kind === "more"));
});

test("carte Téléchargements de l'accueil", () => {
  const all = [
    file("film.crdownload", at(11, 2, 14), 5000),
    file("neuf.pdf", at(11, 2, 9)),
    file("Pres (1).pptx", at(11, 1), 20),
    file("Pres.pptx", at(10, 20), 10),
    file("setup.exe", at(10, 20), 1000),
    file("setup-recent.msi", at(11, 1), 1000),
    dir("Dossier", at(11, 2, 10)),
  ];
  const s = downloadsSummary(all, at(11, 1, 18), NOW, 3);
  assert.deepEqual(s.partial.map((e) => e.name), ["film.crdownload"]);
  assert.deepEqual(s.recent.map((r) => r.entry.name), ["neuf.pdf", "Pres (1).pptx", "setup-recent.msi"]);
  assert.deepEqual(s.recent.map((r) => [r.fresh, r.versions]), [[true, 0], [false, 1], [false, 0]]);
  assert.equal(s.fresh, 1);
  assert.deepEqual(s.installers.map((e) => e.name), ["setup.exe"], "plus d'une semaine seulement");
  assert.deepEqual(s.copies.map((e) => e.name), ["Pres.pptx"], "la plus récente reste");
  assert.equal(downloadsSummary(all, null, NOW).fresh, 0, "pas de visite connue : rien de « nouveau »");
});

test("téléchargements en cours (Norl : nom final, listé dans downloads-progress.json)", () => {
  const p = (more: Partial<DownloadProgress> = {}): DownloadProgress => ({
    path: String.raw`C:\DL\film.mkv`,
    filename: "film.mkv",
    received: 120 * 2 ** 20,
    total: 412 * 2 ** 20,
    speed: 2 * 2 ** 20,
    state: "progressing",
    startTime: 0,
    awaiting: false,
    ...more,
  });
  const mo = (n: number) => `${Math.round(n / 2 ** 20)} Mo`;
  assert.equal(progressLabel(p(), mo), "120 Mo sur 412 Mo · encore 2 min");
  assert.equal(progressLabel(p({ speed: 0 }), mo), "120 Mo sur 412 Mo");
  assert.equal(progressLabel(p({ total: 0 }), mo), "120 Mo reçus");
  assert.equal(progressLabel(p({ state: "paused" }), mo), "en pause · 120 Mo sur 412 Mo");
  assert.equal(progressLabel(p({ state: "interrupted", total: 0 }), mo), "interrompu · 120 Mo reçus");
  assert.equal(remaining(0.2), "encore 1 s");
  assert.equal(remaining(59), "encore 59 s");
  assert.equal(remaining(3_900), "encore 1 h 05");
  assert.equal(progressRatio(p({ received: 50, total: 200 })), 0.25);
  assert.equal(progressRatio(p({ total: 0 })), null);
  assert.equal(progressRatio(p({ received: 300, total: 200 })), 1);

  const film = file("film.mkv", at(11, 2, 14), 120 * 2 ** 20);
  const all = [film, file("fini.pdf", at(11, 2, 9))];
  const progress = new Map([[pathKey(String.raw`c:\dl\FILM.mkv`), p()]]);
  assert.ok(inProgress(film, progress) && !inProgress(film));
  const l = layout(all, "date", { ...state(), progress });
  assert.deepEqual(heads(l.rows), ["En cours", "Aujourd'hui"]);
  const row = l.rows.find((r) => r.kind === "entry" && r.index === 0);
  assert.ok(row && row.kind === "entry" && row.progress?.total === 412 * 2 ** 20);
  assert.deepEqual(downloadsSummary(all, null, NOW, 5, progress).partial.map((e) => e.name), ["film.mkv"]);
});

// Un dossier déplacé d'un disque à l'autre : tous ses fichiers « créés » dans la
// même minute ; leur modification redevient leur date d'arrivée.
test("fichiers créés en bloc : la modification remplace la création", () => {
  const moved = at(10, 12, 9);
  const old = Array.from({ length: BULK_MIN }, (_, i) => file(`cours${i}.pdf`, moved + i * 1000, 100, { modified: at(8, 1 + i) }));
  const fresh = file("nouveau.pdf", at(11, 2, 10));
  const settled = settleArrivals([...old, fresh]);
  assert.equal(arrival(settled[0]), at(8, 1));
  assert.equal(arrival(settled[BULK_MIN - 1]), at(8, BULK_MIN));
  assert.equal(settled[BULK_MIN], fresh, "un vrai téléchargement garde son objet et sa date");
  // Dans « Par date », plus aucun fichier rangé au 12/11.
  const l = layout([...old, fresh], "date", state());
  assert.ok(l.entries.every((e) => arrival(e) < moved || e === fresh));
});

test("fichiers créés en bloc : sous le seuil, ou modifiés après, rien ne change", () => {
  const moved = at(10, 12, 9);
  const few = Array.from({ length: BULK_MIN - 1 }, (_, i) => file(`a${i}.pdf`, moved, 100, { modified: at(8, 1) }));
  assert.equal(settleArrivals(few), few);
  const later = Array.from({ length: BULK_MIN }, (_, i) => file(`b${i}.pdf`, moved, 100, { modified: at(11, 1) }));
  assert.deepEqual(settleArrivals(later), later);
  assert.equal(settleArrivals(later)[0], later[0]);
});

test("fichiers créés en bloc : la carte Téléchargements suit la même date", () => {
  const moved = at(10, 12, 9);
  const old = Array.from({ length: BULK_MIN }, (_, i) => file(`vieux${i}.pdf`, moved, 100, { modified: at(5, 1 + i) }));
  const s = downloadsSummary([...old, file("hier.zip", at(11, 1))], at(10, 1), NOW);
  assert.equal(s.recent[0].entry.name, "hier.zip");
  assert.equal(s.fresh, 1, "les fichiers déplacés ne comptent pas comme nouveaux");
});
