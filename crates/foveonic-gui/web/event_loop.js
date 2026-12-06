// Suspends the engine's call stacks so the browser can run its event loop and
// deliver GPU callbacks. Each cooperative task runs on its own stack region, so
// the module's stack pointer is switched whenever a task starts, waits or resumes.
let wasm = null;
let hostStack = 0;
let runTask = null;
const savedStacks = new Map();
const waiting = new Map();
// Each task's stack region, and a word written at its lowest address. A task
// that runs past its region overwrites that word or leaves the pointer outside
// the region, which would otherwise corrupt memory without a trace.
const stacks = new Map();
const STACK_CANARY = 0x5ca1ab1e;
const canaryIntact = ({ top, bytes }) => new DataView(wasm.memory.buffer).getUint32(top - bytes, true) === STACK_CANARY;

// A message channel avoids the timer clamp on nested timeouts.
const channel = new MessageChannel();
const turns = [];
channel.port1.onmessage = () => turns.shift()();

// Call once after the module is instantiated and before any task starts.
export function attach(exports) {
  wasm = exports;
  hostStack = wasm.__stack_pointer.value;
  runTask = WebAssembly.promising(wasm.foveonic_task_run);
}

// Only tasks suspend; the module checks that before calling in here.
function leave(task) {
  const pointer = wasm.__stack_pointer.value;
  const stack = stacks.get(task);
  if (pointer > stack.top || pointer <= stack.top - stack.bytes || !canaryIntact(stack)) {
    // Whatever runs before the task's promise settles must not use its stack.
    wasm.__stack_pointer.value = hostStack;
    throw new Error(`task ${task} ran outside its stack`);
  }
  savedStacks.set(task, pointer);
  wasm.__stack_pointer.value = hostStack;
}

export const turn = new WebAssembly.Suspending((task) => {
  leave(task);
  return new Promise((resolve) => {
    turns.push(resolve);
    channel.port2.postMessage(0);
  });
});

export const park = new WebAssembly.Suspending((task, timeoutMilliseconds) => {
  leave(task);
  return new Promise((resolve) => {
    const wait = { resolve };
    waiting.set(task, wait);
    if (timeoutMilliseconds >= 0) {
      setTimeout(() => {
        if (waiting.get(task) === wait) unpark(task);
      }, timeoutMilliseconds);
    }
  });
});

// Chosen files stay with the page. The module reads them by handle and byte range.
const files = [];
export function addFile(file) {
  files.push(file);
  return files.length - 1;
}
export const read_file = new WebAssembly.Suspending(async (task, handle, offset, target, bytes) => {
  leave(task);
  try {
    const range = await files[handle].slice(offset, offset + bytes).arrayBuffer();
    new Uint8Array(wasm.memory.buffer, target, range.byteLength).set(new Uint8Array(range));
    return range.byteLength;
  } catch (error) {
    console.error("file read failed", error);
    return -1;
  }
});

// Small records, such as saved edits, live in the page's local storage.
const STORE_PREFIX = "foveonic:";
const text = (pointer, bytes) => new TextDecoder().decode(new Uint8Array(wasm.memory.buffer, pointer, bytes));
let held = null;
export function store_length(key, keyBytes) {
  const value = globalThis.localStorage?.getItem(STORE_PREFIX + text(key, keyBytes));
  if (value == null) return -1;
  held = new TextEncoder().encode(value);
  return held.length;
}
export function store_read(target) {
  new Uint8Array(wasm.memory.buffer, target, held.length).set(held);
}
export function store_write(key, keyBytes, value, valueBytes) {
  try {
    globalThis.localStorage.setItem(STORE_PREFIX + text(key, keyBytes), text(value, valueBytes));
    return 0;
  } catch (error) {
    console.error("store write failed", error);
    return -1;
  }
}

// Exports leave as downloads, since a page cannot write into a folder.
export function download(name, nameBytes, bytes, length) {
  try {
    // Copy out of module memory, which can grow and detach this view.
    const file = new Blob([new Uint8Array(wasm.memory.buffer, bytes, length).slice()]);
    const link = document.createElement("a");
    link.href = URL.createObjectURL(file);
    link.download = text(name, nameBytes);
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), DOWNLOAD_URL_LIFETIME_MS);
    return 0;
  } catch (error) {
    console.error("download failed", error);
    return -1;
  }
}
// The browser has started reading the file well before this.
const DOWNLOAD_URL_LIFETIME_MS = 60_000;

export function report(message, messageBytes) {
  console.error(text(message, messageBytes));
}

export function unpark(task) {
  const wait = waiting.get(task);
  if (!wait) return;
  waiting.delete(task);
  wait.resolve();
}

export function restore_stack(task) {
  if (task) wasm.__stack_pointer.value = savedStacks.get(task);
}

export function spawn(task, stackBytes) {
  // The caller is still running on its own stack, so the task starts once it gives way.
  queueMicrotask(() => {
    const top = wasm.foveonic_stack_alloc(stackBytes);
    const stack = { top, bytes: stackBytes };
    new DataView(wasm.memory.buffer).setUint32(top - stackBytes, STACK_CANARY, true);
    stacks.set(task, stack);
    wasm.__stack_pointer.value = top;
    const finished = runTask(task);
    wasm.__stack_pointer.value = hostStack;
    finished
      .catch((error) => console.error(`task ${task} stopped`, error))
      .finally(() => {
        wasm.__stack_pointer.value = hostStack;
        if (!canaryIntact(stack)) console.error(`task ${task} ran past its stack`);
        stacks.delete(task);
        savedStacks.delete(task);
        wasm.foveonic_stack_free(top, stackBytes);
      });
  });
}
