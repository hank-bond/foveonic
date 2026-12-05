#!/usr/bin/env node
// Runs the built browser spike in a Chromium-family browser over the DevTools
// protocol: start the engine, hand the page the X3F files, decode their thumbnails,
// then for each one render, change exposure and export a JPEG.
// Usage: node scripts/web_spike_check.mjs <browser-binary> <build-dir> <evidence-dir> [--headed] [--device-scale=N] [--patches=FILE] [--patch-screenshots] [--panic-check] <photo.x3f>...

import { execFileSync, spawn } from "node:child_process";
import { createReadStream, mkdirSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { basename, extname, join, normalize, resolve } from "node:path";

const [browser, build, evidence, ...rest] = process.argv.slice(2);
const flags = rest.filter((value) => value.startsWith("--"));
const photos = rest.filter((value) => !value.startsWith("--"));
if (!photos.length) {
  console.error("usage: web_spike_check.mjs <browser> <build-dir> <evidence-dir> [--headed] <photo.x3f>...");
  process.exit(2);
}
const MEMORY_SAMPLE_MS = 100;
// Optional JSON file of [{ "name": ..., "patch": { partial settings } }] rendered for every photograph.
const patchFile = flags.find((flag) => flag.startsWith("--patches="))?.slice("--patches=".length);
const patches = patchFile ? JSON.parse(readFileSync(patchFile, "utf8")) : [];
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const OPERATION_TIMEOUT_MS = 300_000;

const server = createServer((request, response) => {
  const path = new URL(request.url, "http://localhost").pathname;
  const file = join(build, normalize(path === "/" ? "/index.html" : path));
  try {
    response.writeHead(200, {
      "content-type": TYPES[extname(file)] ?? "application/octet-stream",
      "content-length": statSync(file).size,
    });
    createReadStream(file).pipe(response);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;

const profile = mkdtempSync(join(tmpdir(), "foveonic-web-"));
const child = spawn(browser, [
  ...(flags.includes("--headed") ? [] : ["--headless=new"]),
  "--remote-debugging-port=0",
  `--user-data-dir=${profile}`,
  "--enable-unsafe-webgpu",
  "--no-first-run",
  "--window-size=1500,1000",
  // `--device-scale=2` imitates a high-density display, which raises the working scale.
  ...flags.filter((flag) => flag.startsWith("--device-scale=")).map((flag) => `--force-device-scale-factor=${flag.split("=")[1]}`),
  "about:blank",
]);
const endpoint = await new Promise((resolve, reject) => {
  let log = "";
  child.stderr.on("data", (chunk) => {
    log += chunk;
    const match = log.match(/DevTools listening on (ws:\/\/\S+)/);
    if (match) resolve(match[1]);
  });
  child.on("exit", () => reject(new Error(`browser exited\n${log}`)));
});
const port = new URL(endpoint).port;
const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const socket = new WebSocket(targets.find((target) => target.type === "page").webSocketDebuggerUrl);
await new Promise((resolve) => (socket.onopen = resolve));

let sequence = 0;
const waiting = new Map();
const consoleLines = [];
socket.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.id) {
    waiting.get(message.id)?.(message);
    waiting.delete(message.id);
  } else if (message.method === "Runtime.consoleAPICalled") {
    consoleLines.push(message.params.args.map((a) => a.value ?? a.description).join(" "));
  } else if (message.method === "Log.entryAdded") {
    consoleLines.push(`${message.params.entry.level}: ${message.params.entry.text}`);
  } else if (message.method === "Runtime.exceptionThrown") {
    consoleLines.push(`EXCEPTION ${message.params.exceptionDetails.exception?.description}`);
  }
};
function send(method, params = {}) {
  const id = ++sequence;
  socket.send(JSON.stringify({ id, method, params }));
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${method} timed out`)), OPERATION_TIMEOUT_MS);
    waiting.set(id, (message) => {
      clearTimeout(timer);
      message.error ? reject(new Error(message.error.message)) : resolve(message.result);
    });
  });
}
async function evaluate(expression) {
  const { result, exceptionDetails } = await send("Runtime.evaluate", {
    expression,
    awaitPromise: true,
    returnByValue: true,
  });
  if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
  return result.value;
}
async function screenshot(name) {
  const { data } = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(join(evidence, name), Buffer.from(data, "base64"));
}

// Resident sizes are sampled per browser process kind. They approximate
// retained memory and can miss GPU allocations the system accounts elsewhere.
const peakMiB = {};
function sampleMemory() {
  const rows = execFileSync("ps", ["-axo", "rss=,command="], { encoding: "utf8", maxBuffer: 1 << 26 });
  for (const row of rows.split("\n")) {
    if (!row.includes(profile)) continue;
    const kind = row.match(/--type=([\w-]+)/)?.[1] ?? "browser";
    const mib = Math.round(Number(row.trim().split(/\s+/)[0]) / 1024);
    peakMiB[kind] = Math.max(peakMiB[kind] ?? 0, mib);
  }
}
function takePeaks() {
  sampleMemory();
  const peaks = { ...peakMiB };
  for (const kind of Object.keys(peakMiB)) delete peakMiB[kind];
  return peaks;
}
const sampler = setInterval(sampleMemory, MEMORY_SAMPLE_MS);

mkdirSync(evidence, { recursive: true });
const results = { photos: [] };
let failure = null;
try {
  await send("Runtime.enable");
  await send("Page.enable");
  await send("Log.enable");
  await send("Page.navigate", { url: `${origin}/` });
  results.start = await evaluate(`(async () => {
    while (window.foveonicReady === undefined) await new Promise((r) => setTimeout(r, 50));
    if (!window.foveonicReady) throw new Error(window.foveonicError);
    return window.lastReport;
  })()`);
  results.start_peak_mib = takePeaks();
  // Real files on disk, as a folder choice would supply them. The page sorts by name.
  const { root } = await send("DOM.getDocument");
  const { nodeId } = await send("DOM.querySelector", { nodeId: root.nodeId, selector: "#files" });
  await send("DOM.setFileInputFiles", { nodeId, files: photos.map((photo) => resolve(photo)) });
  results.thumbnails = await evaluate(`(async () => {
    while (window.foveonicFiles !== ${photos.length}) await new Promise((r) => setTimeout(r, 50));
    return window.foveonic.thumbnails();
  })()`);
  if (results.thumbnails.count !== photos.length) throw new Error(`thumbnails: ${JSON.stringify(results.thumbnails)}`);
  results.thumbnails_peak_mib = takePeaks();
  results.thumbnails_wasm_mib = await evaluate(`window.foveonic.wasmBytes().then((bytes) => Math.round(bytes / 2 ** 20))`);
  await screenshot("thumbnails.png");
  const sorted = photos.map((photo) => basename(photo)).sort((a, b) => a.localeCompare(b));
  for (const [index, file] of sorted.entries()) {
    const name = basename(file, extname(file));
    const entry = { name };
    results.photos.push(entry);
    try {
      entry.first_render = await evaluate(`(async () => {
        await window.foveonic.select(${index});
        const status = document.getElementById("status").textContent;
        if (status.startsWith("Render failed")) throw new Error(status);
        const r = window.lastReport, l = window.lastLoad;
        return { model: l.photo.model, extent: l.photo.extent, source_bytes: l.photo.source_bytes,
          white_balance: document.getElementById("white_balance").value,
          color_mode: document.getElementById("color_mode").value, gpu_errors: r.gpu_errors,
          read_ms: l.read_ms, decode_ms: l.decode_ms, render_ms: r.render_ms, present_ms: r.present_ms,
          working_scale: r.working_scale, image_extent: r.image_extent, view_extent: r.view_extent,
          wasm_memory_mib: Math.round((await window.foveonic.wasmBytes()) / 2 ** 20), render_timings: r.render_timings };
      })()`);
      await screenshot(`${name}.png`);
      const exported = await evaluate(`(async () => {
        const bytes = await window.foveonic.exportJpeg();
        let binary = "";
        for (let i = 0; i < bytes.length; i += 32768) binary += String.fromCharCode(...bytes.subarray(i, i + 32768));
        const r = window.lastReport;
        return { report: { wall_ms: r.wall_ms, export_render_ms: r.export_render_ms, export_ms: r.export_ms, export_bytes: r.export_bytes, export_timings: r.export_timings }, base64: btoa(binary) };
      })()`);
      entry.export = exported.report;
      writeFileSync(join(evidence, `${name}.jpg`), Buffer.from(exported.base64, "base64"));
      entry.exposure_renders = await evaluate(`(async () => {
        const samples = [];
        for (const value of [0.5, 1.0, 0.3]) {
          document.getElementById("exposure").value = value;
          await window.foveonic.render();
          const status = document.getElementById("status").textContent;
          if (status.startsWith("Render failed")) throw new Error(status);
          samples.push({ exposure: value, render_ms: window.lastReport.render_ms, wall_ms: window.lastReport.wall_ms });
        }
        return samples;
      })()`);
      entry.settings = await evaluate(`window.foveonic.settings()`);
      entry.patched_renders = [];
      for (const { name: label, patch } of patches) {
        const outcome = await evaluate(`window.foveonic.renderWith(${JSON.stringify(patch)}).then(
          (report) => ({ render_ms: report.render_ms }),
          (error) => ({ error: String(error.message).slice(0, 1200) }))`);
        entry.patched_renders.push({ name: label, ...outcome });
        if (flags.includes("--patch-screenshots")) await screenshot(`${name}--${label}.png`);
      }
    } catch (error) {
      entry.error = error.message.slice(0, 1500);
    }
    entry.wasm_memory_mib = await evaluate(`window.foveonic.wasmBytes().then((bytes) => Math.round(bytes / 2 ** 20))`).catch(() => null);
    entry.peak_mib = takePeaks();
  }
  if (flags.includes("--task-check")) {
    // Cooperative tasks must keep their own stack contents across waits.
    results.tasks = await evaluate("window.foveonic.tasks()");
    if (results.tasks.split(" ").sort().join(" ") !== "1:true 2:true 3:true 4:true") {
      throw new Error(`task check: ${results.tasks}`);
    }
  }
  if (flags.includes("--panic-check")) {
    // A panic must surface its message, and later requests must report it instead of hanging.
    const failure = (expression) => evaluate(`${expression}.then(() => "no error", (error) => error.message)`);
    results.panic = [await failure("window.foveonic.panic()"), await failure("window.foveonic.exportJpeg()")];
    if (!results.panic.every((message) => message.includes("panic requested by the check"))) {
      throw new Error(`panic check: ${JSON.stringify(results.panic)}`);
    }
  }
  results.browser = await evaluate(`({ device_memory_gb: navigator.deviceMemory, user_agent: navigator.userAgent })`);
} catch (error) {
  failure = error;
  results.page_status = await evaluate(`document.getElementById("status")?.textContent`).catch(() => null);
}
clearInterval(sampler);
results.console = consoleLines.map((line) => line.slice(0, 600));
writeFileSync(join(evidence, "results.json"), JSON.stringify(results, null, 1));
socket.close();
child.kill();
server.close();
if (failure) {
  console.error(`FAILED: ${failure.message}`);
  console.error(JSON.stringify(results, null, 1).slice(0, 6000));
  process.exit(1);
}
const failed = results.photos.filter((photo) => photo.error);
console.log(`${results.photos.length - failed.length} of ${results.photos.length} photographs rendered and exported`);
process.exit(failed.length ? 1 : 0);
