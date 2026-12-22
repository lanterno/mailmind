// The browser's core: a dedicated worker running mm-wasm. Only a dedicated worker has the synchronous file
// handles the database's VFS needs, and here the core's work never holds up the page's frames.
import init, { Core, buildFixture, databaseExists, fixtureKeyHex, installStorage, sqliteMemoryUsed } from "../../wasm/mm_wasm.js";
import wasmUrl from "../../wasm/mm_wasm_bg.wasm?url";
import type { CoreStatus } from "./transport";

// What the page asks for: the database to open, and how big a demo mailbox to make if it is not there yet.
export interface Boot {
  database: string;
  messages: number;
}

// The first message is the boot; every later one is a line for the core.
export type ToWorker = { boot: Boot } | string;
// The core's answers, each to the line before it in turn, and the worker's own status.
export type FromWorker = string | { status: CoreStatus };

interface WorkerScope {
  postMessage(message: FromWorker): void;
  onmessage: ((event: MessageEvent<ToWorker>) => void) | null;
}

const scope = self as unknown as WorkerScope & Record<string, unknown>;
let core: Core | undefined;
const early: string[] = [];
// The first line is timed, for `just web measure`: the list's open, with its first window.
let timed = false;

scope.onmessage = (event) => {
  const data = event.data;
  if (typeof data !== "string") {
    void start(data.boot);
  } else if (core) {
    answer(core, data);
  } else {
    early.push(data);
  }
};

function answer(open: Core, line: string): void {
  const start = performance.now();
  scope.postMessage(open.answer(line));
  if (!timed) performance.measure("mailmind:list-open", { start });
  timed = true;
}

function status(state: CoreStatus): void {
  scope.postMessage({ status: state });
}

async function start(boot: Boot): Promise<void> {
  try {
    const wasm = await init({ module_or_path: wasmUrl });
    performance.mark("mailmind:wasm-ready");
    await installStorage();
    performance.mark("mailmind:storage-ready");
    if (!databaseExists(boot.database)) {
      status({ state: "building", messages: boot.messages });
      buildFixture(boot.database, boot.messages);
    }
    // Step 0 opens only the demo mailbox, whose key guards only fictional mail.
    core = Core.open(boot.database, fixtureKeyHex());
    performance.mark("mailmind:core-open");
    // For `just web measure`, which reads it through Playwright's handle on this worker.
    scope.mailmindMemory = () => ({ wasm: wasm.memory.buffer.byteLength, sqlite: sqliteMemoryUsed() });
    status({ state: "ready" });
    for (const line of early.splice(0)) answer(core, line);
  } catch (e) {
    status({ state: "failed", detail: e instanceof Error ? e.message : String(e) });
  }
}
