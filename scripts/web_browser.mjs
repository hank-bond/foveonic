#!/usr/bin/env node
// Runs the browser build of the interface in a Chromium-family browser over the
// DevTools protocol, following a list of steps and saving screenshots and downloads.
// Usage: node scripts/web_browser.mjs <browser-binary> <build-dir> <evidence-dir> [--headed] [--steps=FILE] [--init=SCRIPT] <photo.x3f>...
// `--init` runs a script in the page before its own, such as one removing a browser feature.
// Steps are JSON: [{ "wait": ms }, { "shot": "name" }, { "files": true }, { "click": [x, y] },
// { "drag": [x0, y0, x1, y1] }, { "move": [x0, y0, x1, y1] }, { "wheel": [x, y, deltaY] },
// { "key": "ArrowRight" }, { "evaluate": "expression", "label": "name" },
// { "download": "name.jpg" }, { "compare": "name.jpg", "with": "native.jpg",
// "differing": fraction, "largest": level }, { "until": "expression", "timeout": ms },
// { "press": "label", "timeout": ms }, { "reload": true }, { "open": "/path/" },
// { "serve": "build-dir" },
// { "requested": "regex", "most": count }]. A `serve` step serves another build from then
// on. An `open` step loads another page of the served folder, as a reload does. A `requested` step fails if more than `most` requests for matching paths reached
// the server since the previous `requested` step; without `most` it only starts counting.
// An `until` step evaluates the expression
// until it is truthy. A `press` step waits until the interface draws an enabled
// button with that label, then clicks its middle. A `download` step waits for that file in
// <evidence-dir>/downloads. A `compare` step decodes both JPEGs, compares every fifth
// pixel byte and fails above the given fraction of differing bytes or largest difference.
// A `drag` or `move` may give its line as an expression the page evaluates.
// `drag`, `move` and `wheel` take an optional `pace` in milliseconds between
// pointer events; `move` and `wheel` also take a `count` of events. An
// `evaluate` step awaits a returned promise and fails on an exception. Each
// photo is also served at /photos/<name>. Any page error fails the check.
// Without a step file the check waits for startup, supplies the files and
// takes a screenshot after each.

import { spawn } from "node:child_process";
import { createReadStream, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { basename, extname, join, normalize, resolve } from "node:path";

const [browser, build, evidence, ...rest] = process.argv.slice(2);
const flags = rest.filter((value) => value.startsWith("--"));
const photos = rest.filter((value) => !value.startsWith("--"));
if (!evidence) {
  console.error("usage: web_browser.mjs <browser> <build-dir> <evidence-dir> [--headed] [--steps=FILE] [--init=SCRIPT] <photo.x3f>...");
  process.exit(2);
}
const initScript = flags.find((flag) => flag.startsWith("--init="))?.slice("--init=".length);
const stepFile = flags.find((flag) => flag.startsWith("--steps="))?.slice("--steps=".length);
const steps = stepFile
  ? JSON.parse(readFileSync(stepFile, "utf8"))
  : [{ wait: 6000 }, { shot: "started" }, { files: true }, { wait: 8000 }, { shot: "opened" }];
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const TIMEOUT_MS = 120_000;
const DRAG_STEPS = 12;
// Pause between pointer events unless a step sets its own `pace`.
const POINTER_PACE_MS = 30;
const DOWNLOAD_POLL_MS = 250;
const UNTIL_POLL_MS = 100;
const PROFILE_REMOVAL_RETRIES = 10;
const PROFILE_REMOVAL_DELAY_MS = 200;
const COMPARED_BYTE_STRIDE = 5;

// The photos are also served by name under /photos/, so a step can place them in the page's own storage.
const PHOTOS_PATH = "/photos/";
let served = build;
let requested = [];
const server = createServer((request, response) => {
  const path = new URL(request.url, "http://localhost").pathname;
  requested.push(path);
  try {
    const photo = path.startsWith(PHOTOS_PATH) && photos.find((photo) => basename(photo) === decodeURIComponent(path.slice(PHOTOS_PATH.length)));
    const file = photo ? resolve(photo) : join(served, normalize(path.endsWith("/") ? `${path}index.html` : path));
    response.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream", "content-length": statSync(file).size });
    createReadStream(file).pipe(response);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = `http://127.0.0.1:${server.address().port}`;

mkdirSync(evidence, { recursive: true });
const profile = mkdtempSync(join(resolve(evidence), "profile-"));
const child = spawn(browser, [
  ...(flags.includes("--headed") ? [] : ["--headless=new"]),
  "--remote-debugging-port=0",
  `--user-data-dir=${profile}`,
  "--enable-unsafe-webgpu",
  // Keep the browser's stored passwords out of the system keychain (macOS) or
  // keyring (Linux), which would otherwise prompt.
  "--use-mock-keychain",
  "--password-store=basic",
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
const downloads = resolve(evidence, "downloads");

async function waitForDownload(name, timeout = TIMEOUT_MS) {
  const deadline = Date.now() + timeout;
  while (!existsSync(join(downloads, name))) {
    if (Date.now() > deadline) throw new Error(`no download named ${name}`);
    await pause(DOWNLOAD_POLL_MS);
  }
}

// Decodes in the page without color conversion, so both files keep their encoded values.
async function compare({ compare: name, with: native, differing, largest }) {
  const { result, exceptionDetails } = await send("Runtime.evaluate", {
    awaitPromise: true,
    returnByValue: true,
    expression: `(async (files, stride) => {
      const pixels = await Promise.all(files.map(async (base64) => {
        const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
        const image = await createImageBitmap(new Blob([bytes]), { colorSpaceConversion: "none" });
        const canvas = new OffscreenCanvas(image.width, image.height);
        const context = canvas.getContext("2d");
        context.drawImage(image, 0, 0);
        return { width: image.width, height: image.height, data: context.getImageData(0, 0, image.width, image.height).data };
      }));
      const [web, native] = pixels;
      if (web.width !== native.width || web.height !== native.height) return { extent: [[web.width, web.height], [native.width, native.height]] };
      let compared = 0, differing = 0, largest = 0;
      for (let at = 0; at < web.data.length; at += stride) {
        if (at % 4 === 3) continue;
        const difference = Math.abs(web.data[at] - native.data[at]);
        compared += 1;
        differing += difference > 0;
        largest = Math.max(largest, difference);
      }
      return { compared, differing: differing / compared, largest };
    })(${JSON.stringify([readFileSync(join(downloads, name)), readFileSync(native)].map((bytes) => bytes.toString("base64")))}, ${COMPARED_BYTE_STRIDE})`,
  });
  if (exceptionDetails) throw new Error(`${name}: ${exceptionDetails.exception?.description ?? exceptionDetails.text}`);
  const measured = result.value;
  console.log(`${name}: ${JSON.stringify(measured)}`);
  if (measured.extent) throw new Error(`${name}: extents differ ${JSON.stringify(measured.extent)}`);
  if (measured.differing > differing || measured.largest > largest) {
    throw new Error(`${name}: ${(measured.differing * 100).toFixed(4)}% of bytes differ, largest ${measured.largest}; allowed ${(differing * 100).toFixed(4)}% and ${largest}`);
  }
}
async function evaluate(expression, label) {
  const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
  if (exceptionDetails) throw new Error(`${label ?? "evaluate"}: ${exceptionDetails.exception?.description ?? exceptionDetails.text}`);
  return result.value;
}

// Polls until the expression is truthy and returns its value.
async function until(expression, timeout = TIMEOUT_MS) {
  const deadline = Date.now() + timeout;
  let value;
  while (!(value = await evaluate(expression, expression))) {
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${expression}`);
    await pause(UNTIL_POLL_MS);
  }
  return value;
}

async function buttonMiddle(label, timeout) {
  const [left, top, right, bottom] = await until(
    `window.foveonicControls()?.buttons.find((button) => button.label === ${JSON.stringify(label)} && button.enabled)?.rect`,
    timeout,
  );
  return [(left + right) / 2, (top + bottom) / 2];
}

const mouse = (type, x, y, extra = {}) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1, ...extra });

let failure = null;
try {
  await send("Runtime.enable");
  await send("Page.enable");
  await send("Log.enable");
  // Panics report their stack, and the engine's frames sit below the panic machinery.
  await send("Page.addScriptToEvaluateOnNewDocument", { source: "Error.stackTraceLimit = 64;" });
  if (initScript) await send("Page.addScriptToEvaluateOnNewDocument", { source: initScript });
  // Exports arrive as downloads.
  await send("Page.setDownloadBehavior", { behavior: "allow", downloadPath: downloads });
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
    if (step.serve) served = step.serve;
    if (step.reload || step.open) {
      // The new page has not replaced the old when the command returns, so later
      // steps wait until this mark is gone.
      await evaluate("window.foveonicBeforeReload = true", "reload");
      await (step.open ? send("Page.navigate", { url: origin + step.open }) : send("Page.reload"));
      await until("!window.foveonicBeforeReload && document.readyState === 'complete'");
    }
    if (step.requested) {
      const matching = requested.filter((path) => new RegExp(step.requested).test(path));
      requested = [];
      if (step.most !== undefined && matching.length > step.most) throw new Error(`the server was asked for ${matching.join(", ")}`);
    }
    if (step.until) await until(step.until, step.timeout);
    const click = step.press ? await buttonMiddle(step.press, step.timeout) : step.click;
    if (click) {
      const [x, y] = click;
      await mouse("mouseMoved", x, y, { button: "none" });
      await mouse("mousePressed", x, y);
      await mouse("mouseReleased", x, y);
    }
    if (step.drag) {
      const [x0, y0, x1, y1] = typeof step.drag === "string" ? await evaluate(step.drag, "drag") : step.drag;
      await mouse("mouseMoved", x0, y0, { button: "none" });
      await mouse("mousePressed", x0, y0);
      for (let at = 1; at <= DRAG_STEPS; at++) {
        await mouse("mouseMoved", x0 + ((x1 - x0) * at) / DRAG_STEPS, y0 + ((y1 - y0) * at) / DRAG_STEPS);
        await pause(step.pace ?? POINTER_PACE_MS);
      }
      await mouse("mouseReleased", x1, y1);
    }
    if (step.move) {
      const [x0, y0, x1, y1] = typeof step.move === "string" ? await evaluate(step.move, "move") : step.move;
      const count = step.count ?? DRAG_STEPS;
      for (let at = 0; at <= count; at++) {
        await mouse("mouseMoved", x0 + ((x1 - x0) * at) / count, y0 + ((y1 - y0) * at) / count, { button: "none" });
        await pause(step.pace ?? POINTER_PACE_MS);
      }
    }
    if (step.wheel) {
      const [x, y, deltaY] = step.wheel;
      for (let at = 0; at < (step.count ?? DRAG_STEPS); at++) {
        await mouse("mouseWheel", x, y, { button: "none", deltaX: 0, deltaY });
        await pause(step.pace ?? POINTER_PACE_MS);
      }
    }
    if (step.evaluate) console.log(`${step.label ?? step.evaluate}: ${JSON.stringify(await evaluate(step.evaluate, step.label))}`);
    if (step.download) await waitForDownload(step.download, step.timeout);
    if (step.compare) await compare(step);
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
const exited = new Promise((done) => child.once("exit", done));
child.kill();
await exited;
// Chrome's helper processes can still be writing to the profile after the browser exits.
rmSync(profile, { recursive: true, force: true, maxRetries: PROFILE_REMOVAL_RETRIES, retryDelay: PROFILE_REMOVAL_DELAY_MS });
server.close();
const problems = consoleLines.filter((line) => /^(error|EXCEPTION)/.test(line) && !line.includes("404"));
console.log(`${consoleLines.length} console lines, ${problems.length} errors`);
for (const line of problems.slice(0, 6)) console.log(line.slice(0, 1500));
if (failure) console.error(`FAILED: ${failure.message}`);
process.exit(failure || problems.length ? 1 : 0);
