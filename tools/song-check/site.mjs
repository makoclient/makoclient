import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { setTimeout as wait } from "node:timers/promises";

const out = process.argv[2];
mkdirSync(out, { recursive: true });
const serve = spawn("node", ["tools/serve.mjs", "web", "4321"], { stdio: "inherit" });
const chrome = spawn("google-chrome", ["--headless=new", "--no-sandbox", "--hide-scrollbars", "--remote-debugging-port=9222", "--remote-allow-origins=*", "--user-data-dir=/tmp/song-check-chrome", "--window-size=1440,900", "about:blank"], { stdio: ["ignore", "ignore", "inherit"] });
let page = null;
for (let tries = 0; !page && tries < 60; tries++) {
  await wait(1000);
  page = await fetch("http://127.0.0.1:9222/json/new?about:blank", { method: "PUT" }).then((answer) => answer.json()).catch(() => null);
}
console.log("browser ready", Boolean(page));
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((done) => socket.addEventListener("open", done));
let count = 0;
const waiting = new Map();
socket.addEventListener("message", (event) => {
  const message = JSON.parse(event.data);
  if (message.method === "Runtime.exceptionThrown") console.log("PAGE ERROR", JSON.stringify(message.params).slice(0, 400));
  waiting.get(message.id)?.(message.result ?? message.error);
});
const send = (method, params = {}) => new Promise((done) => {
  waiting.set(++count, done);
  socket.send(JSON.stringify({ id: count, method, params }));
});
const run = async (expression) => {
  const answer = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (answer.exceptionDetails) console.log("FAILED", expression, answer.exceptionDetails.text);
  return answer.result?.value;
};
const shot = async (name) => {
  const { data } = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(`${out}/${name}.png`, Buffer.from(data, "base64"));
};
await send("Page.enable");
await send("Runtime.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send("Page.navigate", { url: "http://127.0.0.1:4321/" });
await wait(3000);
for (let y = 0; y < 6000; y += 300) {
  await run(`scrollTo(0, ${y})`);
  await wait(60);
  if (await run(`!!document.querySelector(".mk")`)) break;
}
await wait(1500);
await run(`document.querySelector(".mk").scrollIntoView({ block: "center" })`);
await wait(800);
const click = (selector) => run(`document.querySelector('${selector}').click()`);
await click('[data-act="toggle"][data-id="now_playing"]');
await run(`document.querySelector('[data-act="toggle"][data-id="now_playing"]').scrollIntoView({ block: "center" })`);
await run(`document.querySelector(".mk").scrollIntoView({ block: "center" })`);
await wait(500);
await shot("1-list");
await click('[data-act="gear"][data-id="now_playing"]');
await wait(500);
await shot("2-settings");
for (const _ of [1, 2, 3]) await run(`document.querySelectorAll('[data-act="step"][data-id="now_playing"][data-key="lyrics"]')[1].click()`);
await wait(500);
await shot("3-settings-lyrics");
await click('[data-act="close"]');
await wait(900);
await shot("4-game");
for (const path of ["privacy.html", "server-control.html"]) {
  await send("Page.navigate", { url: `http://127.0.0.1:4321/${path}` });
  await wait(1500);
  console.log(path, await run(`(() => { const found = [...document.querySelectorAll("dt, code")].find((part) => /^(Song lyrics|now_playing)/.test(part.textContent.trim())); found?.scrollIntoView({ block: "center", behavior: "instant" }); return Boolean(found); })()`));
  await wait(400);
  await shot(path.replace(".html", ""));
}
socket.close();
chrome.kill();
serve.kill();
process.exit(0);
