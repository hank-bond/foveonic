// Spike page: browses a chosen folder and edits one photograph. The engine runs in a worker.
const element = (id) => document.getElementById(id);
const status = element("status");
const view = element("view");
const stage = element("stage");
const browser = element("browser");

if (!("gpu" in navigator) || !("Suspending" in WebAssembly) || !view.transferControlToOffscreen) {
  status.textContent = "This spike needs WebGPU and WebAssembly JSPI (current desktop Chrome or Edge).";
  throw new Error("unsupported browser");
}

const worker = new Worker("./worker.js", { type: "module" });
const waiting = new Map();
let sequence = 0;
worker.onmessage = ({ data }) => {
  const { resolve, reject } = waiting.get(data.id);
  waiting.delete(data.id);
  if (data.error) reject(new Error(data.error));
  else resolve(data);
};
worker.onerror = (event) => {
  status.textContent = `Worker failed: ${event.message}`;
  for (const { reject } of waiting.values()) reject(new Error(event.message));
  waiting.clear();
};
function ask(kind, payload = {}, transfer = []) {
  return new Promise((resolve, reject) => {
    const id = ++sequence;
    waiting.set(id, { resolve, reject });
    worker.postMessage({ id, kind, ...payload }, transfer);
  });
}
function show(report) {
  window.lastReport = report;
  status.textContent = JSON.stringify(report, null, 1);
}

let files = [];
let selected = -1;
// The loaded photograph's settings. Widgets edit a few of them.
let settings = null;

// Device pixels the photograph may fill.
function bounds() {
  const ratio = window.devicePixelRatio || 1;
  return [Math.floor(stage.clientWidth * ratio), Math.floor(stage.clientHeight * ratio)];
}
function current() {
  settings.white_balance = element("white_balance").value;
  settings.color_mode = element("color_mode").value;
  settings.exposure = Number(element("exposure").value);
  settings.saturation = Number(element("saturation").value);
  return JSON.stringify(settings);
}
function showRendered(report) {
  const ratio = window.devicePixelRatio || 1;
  view.style.width = `${report.view_extent[0] / ratio}px`;
  view.style.height = `${report.view_extent[1] / ratio}px`;
  view.hidden = false;
  show(report);
}

let pending = false;
let rendering = null;
// Slider drags coalesce: only the latest settings render after the current one.
function render() {
  if (!settings) return Promise.resolve();
  pending = true;
  rendering ??= (async () => {
    // A failed render must not drop a newer edit that is already waiting.
    while (pending && settings) {
      pending = false;
      try {
        showRendered((await ask("render", { settings: current(), bounds: bounds() })).report);
      } catch (error) {
        status.textContent = `Render failed: ${error.message}`;
      }
    }
    rendering = null;
  })();
  return rendering;
}

// Render with a partial settings object merged over the current settings,
// reaching controls this page has no widgets for.
async function renderWith(patch) {
  const merge = (target, source) => {
    for (const [key, value] of Object.entries(source)) {
      if (value && typeof value === "object" && !Array.isArray(value) && target[key] && typeof target[key] === "object") {
        merge(target[key], value);
      } else {
        target[key] = value;
      }
    }
    return target;
  };
  const patched = JSON.stringify(merge(JSON.parse(current()), patch));
  return (await ask("render", { settings: patched, bounds: bounds() })).report;
}

async function exportJpeg() {
  const { report, bytes } = await ask("export", { settings: current() });
  show(report);
  return bytes;
}

function options(select, values, chosen) {
  select.replaceChildren(...values.map((value) => new Option(value, value, false, value === chosen)));
}

// No photograph is loaded: nothing to render or export until one is chosen.
function unload() {
  settings = null;
  selected = -1;
  element("export").disabled = true;
  for (const tile of browser.children) tile.classList.remove("selected");
}

let choices = 0;
async function select(index) {
  const choice = ++choices;
  // Wait out a render of the previous photograph so its settings never reach this one.
  await rendering;
  unload();
  status.textContent = `Decoding ${files[index].name}…`;
  const { report, settings: loaded } = await ask("open", { index });
  // A later choice replaced this one while it decoded.
  if (choice !== choices) return;
  selected = index;
  browser.children[index].classList.add("selected");
  settings = JSON.parse(loaded);
  options(element("white_balance"), report.photo.white_balance_presets, settings.white_balance);
  options(element("color_mode"), report.photo.color_mode_presets, settings.color_mode);
  for (const id of ["exposure", "saturation"]) {
    element(id).value = settings[id];
    element(`${id}_value`).textContent = settings[id];
  }
  element("export").disabled = false;
  window.lastLoad = report;
  await render();
}

const thumbnails = { requested: new Map(), count: 0, failed: 0, ms: 0, fetches: 0, fetched_bytes: 0 };
function thumbnail(index) {
  if (thumbnails.requested.has(index)) return thumbnails.requested.get(index);
  const tile = browser.children[index];
  const loading = ask("thumbnail", { index }).then(
    ({ width, height, rotation, rgba, ms, fetches, fetched_bytes }) => {
      if (!tile.isConnected) return;
      const upright = new OffscreenCanvas(width, height);
      upright.getContext("2d").putImageData(new ImageData(new Uint8ClampedArray(rgba.buffer), width, height), 0, 0);
      const canvas = tile.querySelector("canvas");
      const turned = rotation === 90 || rotation === 270;
      canvas.width = turned ? height : width;
      canvas.height = turned ? width : height;
      const context = canvas.getContext("2d");
      context.translate(canvas.width / 2, canvas.height / 2);
      context.rotate((rotation * Math.PI) / 180);
      context.drawImage(upright, -width / 2, -height / 2);
      thumbnails.count += 1;
      thumbnails.ms += ms;
      thumbnails.fetches += fetches;
      thumbnails.fetched_bytes += fetched_bytes;
    },
    (error) => {
      // A tile removed by a newer file list no longer counts.
      if (!tile.isConnected) return;
      thumbnails.failed += 1;
      tile.title = `${tile.title}: ${error.message}`;
      tile.classList.add("failed");
    },
  );
  thumbnails.requested.set(index, loading);
  return loading;
}
// Only tiles scrolled into view ask for their thumbnail.
const visible = new IntersectionObserver(
  (entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      visible.unobserve(entry.target);
      thumbnail(Number(entry.target.dataset.index));
    }
  },
  { root: browser, rootMargin: "0px 400px" },
);

async function setFiles(list) {
  choices += 1;
  files = list.filter((file) => /\.x3f$/i.test(file.name)).sort((a, b) => a.name.localeCompare(b.name));
  unload();
  visible.disconnect();
  thumbnails.requested.clear();
  Object.assign(thumbnails, { count: 0, failed: 0, ms: 0, fetches: 0, fetched_bytes: 0 });
  await ask("files", { list: files });
  browser.replaceChildren(
    ...files.map((file, index) => {
      const tile = document.createElement("button");
      tile.className = "tile";
      tile.title = file.name;
      tile.dataset.index = index;
      tile.append(document.createElement("canvas"), Object.assign(document.createElement("span"), { textContent: file.name }));
      tile.addEventListener("click", () => select(index).catch((error) => (status.textContent = error.message)));
      visible.observe(tile);
      return tile;
    }),
  );
  status.textContent = `${files.length} photographs. Choose one.`;
  window.foveonicFiles = files.length;
}

element("folder").addEventListener("click", async () => {
  // The native picker reads a folder in place. Other browsers use the upload-style input.
  if (!window.showDirectoryPicker) return element("folder_input").click();
  const directory = await window.showDirectoryPicker().catch(() => null);
  if (!directory) return;
  try {
    const list = [];
    for await (const entry of directory.values()) {
      if (entry.kind === "file" && /\.x3f$/i.test(entry.name)) list.push(await entry.getFile());
    }
    await setFiles(list);
  } catch (error) {
    status.textContent = `Could not read the folder: ${error.message}`;
  }
});
for (const id of ["files", "folder_input"]) {
  element(id).addEventListener("change", (event) => setFiles([...event.target.files]));
}
for (const id of ["white_balance", "color_mode"]) element(id).addEventListener("change", render);
for (const id of ["exposure", "saturation"]) {
  element(id).addEventListener("input", () => {
    element(`${id}_value`).textContent = element(id).value;
    render();
  });
}
window.addEventListener("resize", render);
element("export").addEventListener("click", async () => {
  const name = files[selected].name.replace(/\.x3f$/i, ".jpg");
  const bytes = await exportJpeg().catch((error) => {
    status.textContent = `Export failed: ${error.message}`;
  });
  if (!bytes) return;
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
  link.download = name;
  link.click();
  URL.revokeObjectURL(link.href);
});

// Test drivers call these without going through dialogs.
window.foveonic = {
  select,
  exportJpeg,
  render,
  renderWith,
  settings: () => JSON.parse(current()),
  wasmBytes: async () => (await ask("memory")).bytes,
  panic: () => ask("panic"),
  tasks: async () => (await ask("tasks")).result,
  // Decode every thumbnail, including tiles not scrolled into view.
  thumbnails: async () => {
    const started = performance.now();
    await Promise.all(files.map((_, index) => thumbnail(index)));
    const { requested, ...totals } = thumbnails;
    return { ...totals, wall_ms: performance.now() - started };
  },
};

try {
  const canvas = view.transferControlToOffscreen();
  show((await ask("start", { canvas }, [canvas])).report);
  status.textContent += "\nReady. Open a folder of X3F files.";
  window.foveonicReady = true;
} catch (error) {
  status.textContent = `Engine failed to start: ${error.message}`;
  window.foveonicReady = false;
  window.foveonicError = error.message;
}
