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

// Addresses arrive as signed 32-bit values, and a 4 GiB heap has addresses
// above 2 GiB, so each is read back as unsigned before use.
const address = (value) => value >>> 0;
const stackPointer = () => address(wasm.__stack_pointer.value);

// The module calls this once at start, before any task starts.
export function attach(exports) {
  // A RUSTFLAGS variable replaces the build's link flags, which export it.
  if (!exports.__stack_pointer) throw new Error("the module does not export __stack_pointer; build it without RUSTFLAGS");
  wasm = exports;
  hostStack = stackPointer();
  runTask = WebAssembly.promising(wasm.foveonic_task_run);
}

// Only tasks suspend; the module checks that before calling in here.
function leave(task) {
  const pointer = stackPointer();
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
    new Uint8Array(wasm.memory.buffer, address(target), range.byteLength).set(new Uint8Array(range));
    return range.byteLength;
  } catch (error) {
    console.error("file read failed", error);
    return -1;
  }
});

// Exports leave as downloads, since a page cannot write into a folder.
export function download(name, bytes) {
  try {
    // Copy out of module memory, which can grow and detach this view.
    const file = new Blob([bytes.slice()]);
    const link = document.createElement("a");
    link.href = URL.createObjectURL(file);
    link.download = name;
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), DOWNLOAD_URL_LIFETIME_MS);
    return true;
  } catch (error) {
    console.error("download failed", error);
    return false;
  }
}
// The browser has started reading the file well before this.
const DOWNLOAD_URL_LIFETIME_MS = 60_000;

export function report(message) {
  console.error(message);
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
    const top = address(wasm.foveonic_stack_alloc(stackBytes));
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
