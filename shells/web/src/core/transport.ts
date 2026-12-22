// How the page reaches the core: a line of JSON in, and the line that answers it out (mm_app::wire). The browser's
// worker and the desktop shell's process each carry them; nothing above this file knows which.
export interface Transport {
  answer(line: string): Promise<string>;
}

// What the carrier says about the core before it can answer: the demo mailbox being made, or a failure to start.
export type CoreStatus = { state: "starting" } | { state: "building"; messages: number } | { state: "ready" } | { state: "failed"; detail: string };
