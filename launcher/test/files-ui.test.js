import assert from "node:assert/strict";
import test from "node:test";
import { filesView, megabytes, rate, timeLeft } from "../files-ui.js";

const MB = 1024 * 1024;
const running = (extra) => ({
  state: "running",
  version: "1.8.9",
  phase: "asset_objects",
  done: 420,
  total: 726,
  bytes_done: 42 * MB,
  bytes_total: 100 * MB,
  percent: 45,
  ...extra,
});

test("a running download says what, from where, how much and how long", () => {
  const view = filesView(running(), 8 * MB);
  assert.equal(view.title, "Downloading Minecraft 1.8.9 from Mojang, only needed once");
  assert.equal(
    view.detail,
    "Sounds, music and languages, 420 of 726 files, 42.0 MB of 100.0 MB, 8.0 MB/s, about 8 s left",
  );
  assert.equal(view.percent, 45);
});

test("steps without a size show only the step", () => {
  const view = filesView(running({ phase: "manifest", bytes_done: 0, bytes_total: 0 }));
  assert.equal(view.detail, "Asking Mojang for the file list");
});

test("a failed download shows the reason and no bar", () => {
  const view = filesView({ state: "failed", message: "connection refused" });
  assert.deepEqual([view.detail, view.percent], ["connection refused", null]);
  assert.equal(filesView({ state: "idle" }), null);
});

test("the speed comes from recent samples only", () => {
  const samples = [
    { at: 0, bytes: 0 },
    { at: 9000, bytes: 10 * MB },
    { at: 10000, bytes: 14 * MB },
  ];
  assert.equal(rate(samples, 10000), 4 * MB);
  assert.equal(rate([], 0), 0);
  assert.equal(rate([{ at: 1, bytes: 5 }], 1), 0);
});

test("sizes and times are short", () => {
  assert.equal(megabytes(1.5 * MB), "1.5 MB");
  assert.equal(timeLeft(0.2), "about 1 s left");
  assert.equal(timeLeft(90), "about 2 min left");
  assert.equal(timeLeft(Infinity), "");
});

test("java runtime manifest step shows only the step when totals are zero", () => {
  const view = filesView(
    running({
      phase: "java",
      done: 0,
      total: 0,
      bytes_done: 0,
      bytes_total: 0,
      percent: 0,
    }),
  );
  assert.equal(view.detail, "Java runtime from Mojang");
  assert.equal(view.percent, 0);
});

test("java runtime download step shows file count, megabytes, speed, ETA, and percent", () => {
  const view = filesView(
    running({
      phase: "java",
      done: 120,
      total: 300,
      bytes_done: 20 * MB,
      bytes_total: 60 * MB,
      percent: 33,
    }),
    5 * MB,
  );
  assert.equal(
    view.detail,
    "Java runtime from Mojang, 120 of 300 files, 20.0 MB of 60.0 MB, 5.0 MB/s, about 8 s left",
  );
  assert.equal(view.percent, 33);
});

test("a failed java runtime download shows the error message", () => {
  const view = filesView({
    state: "failed",
    message: "failed to download Java runtime from Mojang",
  });
  assert.equal(view.title, "Could not download the Minecraft files");
  assert.equal(view.detail, "failed to download Java runtime from Mojang");
  assert.equal(view.percent, null);
});
