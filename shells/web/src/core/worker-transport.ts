// The browser's carrier: lines to and from the core's dedicated worker, by postMessage.
import type { CoreStatus, Transport } from "./transport";
import type { Boot, FromWorker, ToWorker } from "./worker";

export class WorkerTransport implements Transport {
  readonly #worker: Worker;
  // Who waits for an answer: the worker answers one line at a time, in the order they were sent.
  readonly #waiting: ((answer: string) => void)[] = [];

  constructor(boot: Boot, onStatus: (status: CoreStatus) => void) {
    this.#worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module", name: "mailmind-core" });
    this.#worker.onmessage = (event: MessageEvent<FromWorker>) => {
      if (typeof event.data === "string") this.#waiting.shift()?.(event.data);
      else onStatus(event.data.status);
    };
    this.#worker.onerror = (event) => onStatus({ state: "failed", detail: event.message || "the core's worker stopped" });
    this.#post({ boot });
  }

  answer(line: string): Promise<string> {
    return new Promise((resolve) => {
      this.#waiting.push(resolve);
      this.#post(line);
    });
  }

  #post(message: ToWorker): void {
    this.#worker.postMessage(message);
  }
}
