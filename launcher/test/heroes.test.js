import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import { applyHero, DEFAULT_HERO, HEROES, heroById } from "../heroes.js";

const css = readFileSync(new URL("../style.css", import.meta.url), "utf8");

function banner() {
  const art = { dataset: {} };
  return { dataset: {}, art, querySelector: () => art };
}

test("the reef picture is the default and every hero has a style", () => {
  const ids = HEROES.map((hero) => hero.id);
  assert.deepEqual(ids, ["reef", "ocean", "glow", "grid", "plain"]);
  assert.equal(DEFAULT_HERO, "reef");
  for (const hero of HEROES) {
    const rule = hero.art
      ? `[data-art="${hero.art}"]`
      : `[data-hero="${hero.id}"] .banner-art::before`;
    assert.ok(css.includes(rule), hero.id);
  }
});

test("an unknown hero falls back to the default", () => {
  assert.equal(heroById("missing").id, DEFAULT_HERO);
  assert.equal(heroById("grid").id, "grid");
});

test("a picture hero puts its art on the banner layer", () => {
  const element = banner();
  applyHero(element, heroById("ocean"));
  assert.deepEqual(element.dataset, { hero: "ocean" });
  assert.deepEqual(element.art.dataset, { art: "ocean", focus: "240,110", top: "30" });
});

test("a CSS hero clears the picture", () => {
  const element = banner();
  applyHero(element, heroById("ocean"));
  applyHero(element, heroById("plain"));
  assert.deepEqual(element.dataset, { hero: "plain" });
  assert.deepEqual(element.art.dataset, {});
});
