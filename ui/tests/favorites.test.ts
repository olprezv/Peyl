// Jalon 25 : les favoris de l'explorateur (src/explorer/favorites.ts).
import assert from "node:assert/strict";
import { test } from "node:test";
import { byDigit, colorOf, has, key, move, toggle } from "../src/explorer/favorites.ts";

test("même dossier écrit autrement", () => {
  assert.equal(key("C:\\Cours\\Thermo\\"), key("c:\\cours\\thermo"));
  assert.equal(key("D:\\"), "d:\\", "la racine garde sa barre");
  assert.ok(has(["C:\\Cours\\Thermo"], "c:\\COURS\\thermo\\"));
});

test("ajouter puis retirer", () => {
  const a = toggle([], "D:\\Basics");
  assert.deepEqual(a, ["D:\\Basics"]);
  const b = toggle(a, "C:\\Stage");
  assert.deepEqual(b, ["D:\\Basics", "C:\\Stage"], "ajouté à la fin");
  assert.deepEqual(toggle(b, "d:\\basics\\"), ["C:\\Stage"]);
});

test("ranger", () => {
  const l = ["a", "b", "c", "d"];
  assert.deepEqual(move(l, 0, 2), ["b", "c", "a", "d"]);
  assert.deepEqual(move(l, 3, 0), ["d", "a", "b", "c"]);
  assert.deepEqual(move(l, 1, 99), ["a", "c", "d", "b"]);
  assert.equal(move(l, 2, 2), l);
  assert.equal(move(l, 9, 0), l);
});

test("Ctrl+1 à Ctrl+9", () => {
  const l = ["a", "b"];
  assert.equal(byDigit(l, "1"), "a");
  assert.equal(byDigit(l, "2"), "b");
  assert.equal(byDigit(l, "3"), null);
  assert.equal(byDigit(l, "0"), null);
  assert.equal(byDigit(l, "x"), null);
});

test("couleur du dossier de cours", () => {
  const courses = [
    { path: "D:\\Cours", color: "#111111" },
    { path: "D:\\Cours\\Thermo", color: "#f08a4b" },
  ];
  assert.equal(colorOf("D:\\Cours\\Thermo", courses), "#f08a4b");
  assert.equal(colorOf("d:\\cours\\thermo\\TD", courses), "#f08a4b", "le plus proche");
  assert.equal(colorOf("D:\\Cours\\Anglais", courses), "#111111");
  assert.equal(colorOf("D:\\Cours2", courses), null, "pas un préfixe de nom");
  assert.equal(colorOf("D:\\Basics", courses), null);
});
