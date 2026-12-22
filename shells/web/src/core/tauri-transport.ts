// The desktop's carrier: the core runs in the Tauri process, which answers each line as one command.
import { invoke } from "@tauri-apps/api/core";
import type { Transport } from "./transport";

export class TauriTransport implements Transport {
  answer(line: string): Promise<string> {
    return invoke<string>("core_answer", { line });
  }
}
