// Spike worker: owns the engine, the canvas and the chosen files, so the page
// stays responsive and files can be read synchronously by byte range.
import init, * as app from "./pkg/foveonic_web.js";
import { attach } from "./event_loop.js";

const START = 0, LOAD = 1, RENDER = 2, EXPORT = 3, PANIC_CHECK = 4;
const BUSY = 2;
let wasm = null;
let operation = null;
let files = [];

async function run(op) {
  const started = performance.now();
  const outcome = await operation(op);
  if (outcome === BUSY) throw new Error("another operation is still running");
  const report = JSON.parse(app.report());
  report.wall_ms = performance.now() - started;
  if (outcome) throw new Error(report.error);
  return report;
}

const handlers = {
  async start({ canvas }) {
    wasm = await init();
    attach(wasm);
    operation = WebAssembly.promising(wasm.foveonic_op);
    app.set_canvas(canvas);
    return { report: await run(START) };
  },
  files({ list }) {
    files = list;
    // Thumbnails still queued belong to the previous list.
    for (let at = requests.length - 1; at >= 0; at--) {
      if (requests[at].kind !== "thumbnail") continue;
      postMessage({ id: requests[at].id, error: "the file list changed" });
      requests.splice(at, 1);
    }
    return {};
  },
  thumbnail({ index }) {
    const started = performance.now();
    const decoded = app.thumbnail(files[index]);
    try {
      const rgba = decoded.rgba;
      return {
        width: decoded.width,
        height: decoded.height,
        rotation: decoded.rotation,
        fetches: decoded.fetches,
        fetched_bytes: decoded.fetched_bytes,
        rgba,
        ms: performance.now() - started,
        transfer: [rgba.buffer],
      };
    } finally {
      decoded.free();
    }
  },
  async open({ index }) {
    app.set_input(files[index]);
    return { report: await run(LOAD), settings: app.settings() };
  },
  // Check-only: runs cooperative tasks beside whatever else is queued.
  async tasks() {
    app.task_check();
    await new Promise((resolve) => setTimeout(resolve, 300));
    return { result: app.task_check_result() };
  },
  // Check-only: makes the engine panic.
  async panic() {
    return { report: await run(PANIC_CHECK) };
  },
  async render({ settings, bounds }) {
    app.set_settings(settings);
    app.set_bounds(bounds[0], bounds[1]);
    return { report: await run(RENDER) };
  },
  async export({ settings }) {
    app.set_settings(settings);
    const report = await run(EXPORT);
    const bytes = app.take_export();
    if (!bytes) throw new Error("export produced no file");
    report.export_bytes = bytes.length;
    return { report, bytes, transfer: [bytes.buffer] };
  },
  memory() {
    return { bytes: wasm.memory.buffer.byteLength };
  },
};

// The engine keeps one suspended call stack, so requests run one at a time.
// Thumbnails wait behind anything the person asked for directly.
const requests = [];
let running = false;
let stopped = null;
async function pump() {
  if (running) return;
  running = true;
  while (requests.length) {
    const direct = requests.findIndex((request) => request.kind !== "thumbnail");
    const [{ id, kind, ...payload }] = requests.splice(Math.max(direct, 0), 1);
    if (stopped) {
      postMessage({ id, error: stopped });
      continue;
    }
    try {
      const { transfer = [], ...reply } = await handlers[kind](payload);
      postMessage({ id, ...reply }, transfer);
    } catch (error) {
      // A trap leaves the engine's state unusable, so every later request reports it.
      if (error instanceof WebAssembly.RuntimeError) {
        stopped = `The engine stopped and the page needs reloading: ${app.panic_message() ?? error.message}`;
      }
      postMessage({ id, error: stopped ?? String(error?.message ?? error) });
    }
  }
  running = false;
}
onmessage = ({ data }) => {
  requests.push(data);
  pump();
};
