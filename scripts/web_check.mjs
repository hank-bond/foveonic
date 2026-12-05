#!/usr/bin/env node
// Runs the browser build of the desktop interface in a Chromium-family browser
// over the DevTools protocol, following a list of timed steps and saving screenshots.
// Usage: node scripts/web_gui_check.mjs <browser-binary> <build-dir> <evidence-dir> [--headed] [--steps=FILE] <photo.x3f>...
// Steps are JSON: [{ "wait": ms }, { "shot": "name" }, { "files": true }, { "click": [x, y] },
// { "drag": [x0, y0, x1, y1] }, { "key": "ArrowRight" }, { "evaluate": "expression", "label": "name" }, { "reload": true }]. Without a file the check
// waits for startup, supplies the files and takes a screenshot after each.

import { spawn } from "node:child_process";
import { createReadStream, mkdirSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, normalize, resolve } from "node:path";

const [browser, build, evidence, ...rest] = process.argv.slice(2);
const flags = rest.filter((value) => value.startsWith("--"));
const photos = rest.filter((value) => !value.startsWith("--"));
if (!evidence) {
  console.error("usage: web_gui_check.mjs <browser> <build-dir> <evidence-dir> [--headed] [--steps=FILE] <photo.x3f>...");
  process.exit(2);
}
const stepFile = flags.find((flag) => flag.startsWith("--steps="))?.slice("--steps=".length);
const steps = stepFile
  ? JSON.parse(readFileSync(stepFile, "utf8"))
  : [{ wait: 6000 }, { shot: "started" }, { files: true }, { wait: 8000 }, { shot: "opened" }];
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const TIMEOUT_MS = 120_000;
const DRAG_STEPS = 12;

const server = createServer((request, response) => {
  const path = new URL(request.url, "http://localhost").pathname;
  const file = join(build, normalize(path === "/" ? "/index.html" : path));
  try {
    response.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream", "content-length": statSync(file).size });
    createReadStream(file).pipe(response);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = `http://127.0.0.1:${server.address().port}`;

const child = spawn(browser, [
  ...(flags.includes("--headed") ? [] : ["--headless=new"]),
  "--remote-debugging-port=0",
  `--user-data-dir=${mkdtempSync(join(tmpdir(), "foveonic-web-gui-"))}`,
  "--enable-unsafe-webgpu",
  "--no-first-run",
  "--window-size=1500,1000",
  "about:blank",
]);
const endpoint = await new Promise((found, failed) => {
  let log = "";
  child.stderr.on("data", (chunk) => {
    log += chunk;
    const match = log.match(/DevTools listening on (ws:\/\/\S+)/);
    if (match) found(match[1]);
  });
  child.on("exit", () => failed(new Error(`browser exited\n${log}`)));
});
const targets = await (await fetch(`http://127.0.0.1:${new URL(endpoint).port}/json`)).json();
const socket = new WebSocket(targets.find((target) => target.type === "page").webSocketDebuggerUrl);
await new Promise((opened) => (socket.onopen = opened));

let sequence = 0;
const waiting = new Map();
const consoleLines = [];
socket.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.id) {
    waiting.get(message.id)?.(message);
    waiting.delete(message.id);
  } else if (message.method === "Runtime.consoleAPICalled") {
    consoleLines.push(`${message.params.type}: ${message.params.args.map((a) => a.value ?? a.description).join(" ")}`);
  } else if (message.method === "Log.entryAdded") {
    consoleLines.push(`${message.params.entry.level}: ${message.params.entry.text}`);
  } else if (message.method === "Runtime.exceptionThrown") {
    consoleLines.push(`EXCEPTION ${message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text}`);
  }
};
function send(method, params = {}) {
  const id = ++sequence;
  socket.send(JSON.stringify({ id, method, params }));
  return new Promise((done, failed) => {
    const timer = setTimeout(() => failed(new Error(`${method} timed out`)), TIMEOUT_MS);
    waiting.set(id, (message) => {
      clearTimeout(timer);
      message.error ? failed(new Error(message.error.message)) : done(message.result);
    });
  });
}
const pause = (milliseconds) => new Promise((done) => setTimeout(done, milliseconds));
const mouse = (type, x, y, extra = {}) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1, ...extra });

mkdirSync(evidence, { recursive: true });
let failure = null;
try {
  await send("Runtime.enable");
  await send("Page.enable");
  await send("Log.enable");
  // Panics report their stack, and the engine's frames sit below the panic machinery.
  await send("Page.addScriptToEvaluateOnNewDocument", { source: "Error.stackTraceLimit = 64;" });
  await send("Page.navigate", { url: `${origin}/` });
  for (const step of steps) {
    if (step.wait) await pause(step.wait);
    if (step.shot) {
      // A hung page cannot answer, so a screenshot that times out ends the run.
      const { data } = await send("Page.captureScreenshot", { format: "png" });
      writeFileSync(join(evidence, `${step.shot}.png`), Buffer.from(data, "base64"));
    }
    if (step.files) {
      const { root } = await send("DOM.getDocument");
      const { nodeId } = await send("DOM.querySelector", { nodeId: root.nodeId, selector: "#files" });
      await send("DOM.setFileInputFiles", { nodeId, files: photos.map((photo) => resolve(photo)) });
    }
    if (step.click) {
      const [x, y] = step.click;
      await mouse("mouseMoved", x, y, { button: "none" });
      await mouse("mousePressed", x, y);
      await mouse("mouseReleased", x, y);
    }
    if (step.drag) {
      const [x0, y0, x1, y1] = step.drag;
      await mouse("mouseMoved", x0, y0, { button: "none" });
      await mouse("mousePressed", x0, y0);
      for (let at = 1; at <= DRAG_STEPS; at++) {
        await mouse("mouseMoved", x0 + ((x1 - x0) * at) / DRAG_STEPS, y0 + ((y1 - y0) * at) / DRAG_STEPS);
        await pause(step.pace ?? 30);
      }
      await mouse("mouseReleased", x1, y1);
    }
    if (step.evaluate) {
      const { result } = await send("Runtime.evaluate", { expression: step.evaluate, returnByValue: true });
      console.log(`${step.label ?? step.evaluate}: ${JSON.stringify(result.value)}`);
    }
    if (step.reload) await send("Page.reload");
    if (step.key) {
      await send("Input.dispatchKeyEvent", { type: "keyDown", key: step.key, code: step.key });
      await send("Input.dispatchKeyEvent", { type: "keyUp", key: step.key, code: step.key });
    }
  }
} catch (error) {
  failure = error;
}
writeFileSync(join(evidence, "console.json"), JSON.stringify(consoleLines.map((line) => line.slice(0, 12000)), null, 1));
socket.close();
child.kill();
server.close();
const problems = consoleLines.filter((line) => /^(error|EXCEPTION)/.test(line) && !line.includes("404"));
console.log(`${consoleLines.length} console lines, ${problems.length} errors`);
for (const line of problems.slice(0, 6)) console.log(line.slice(0, 1500));
if (failure) console.error(`FAILED: ${failure.message}`);
process.exit(failure || problems.length ? 1 : 0);
