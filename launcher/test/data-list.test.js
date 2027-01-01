import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (name) => readFileSync(new URL(`../${name}`, import.meta.url), "utf8");

test("the list of what we send names every kind of data in docs/data-we-send.md", () => {
  const page = read("index.html");
  const list = page.slice(page.indexOf('id="data-list"'));
  const end = list.indexOf("</dl>");
  assert.ok(end > 0);
  for (const term of [
    "with Automatic updates off",
    "github.com",
    "Crash reports",
    "playing now",
    "Usage statistics",
    "Quick setup",
    "Beta access",
    "hat you wear",
    "Mako Coins",
    "minutes you played on each day",
    "Discord ID",
    "Cape catalog",
    "Mojang",
    "Modrinth",
    "peakstone.app",
    "lrclib.net",
    "resource pack",
    "open to your network",
  ]) {
    assert.ok(list.slice(0, end).includes(term), term);
  }
});

test("with the reports off the page does not say that nothing is sent", () => {
  assert.ok(!read("app.js").includes("Nothing is sent"));
});
