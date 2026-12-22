// A list held as the core's view: the rows the core says to hold and nothing outside them, so memory stays the same at
// row 10 and at row 90,000.
import type { MailList } from "#contract/MailList";
import type { MessageRow } from "#contract/MessageRow";
import type { RowsShown } from "#contract/RowsShown";
import type { ViewBatch } from "#contract/ViewBatch";
import type { CoreClient } from "./client";

export class HeldList {
  total = 0;
  readonly #client: CoreClient;
  readonly #list: MailList;
  readonly #changed: () => void;
  readonly #failed: (why: string) => void;
  #view: number | undefined;
  #first = 0;
  #rows: (MessageRow | undefined)[] = [];
  #wanted: RowsShown | undefined;
  #asking = false;
  #closed = false;

  // `changed` is told as rows come, and `failed` why they won't.
  constructor(client: CoreClient, list: MailList, changed: () => void, failed: (why: string) => void) {
    this.#client = client;
    this.#list = list;
    this.#changed = changed;
    this.#failed = failed;
  }

  // The rows on screen now. The first shown open the list. One window is asked at a time, since each batch is taken on the
  // rows the one before left, and of those shown meanwhile only the last goes.
  show(shown: RowsShown): void {
    this.#wanted = shown;
    if (!this.#asking) void this.#ask();
  }

  // The list is no longer shown: its view goes once nothing asked of it is still to come.
  close(): void {
    this.#closed = true;
    if (!this.#asking) this.#letGo();
  }

  // The row at a position in the list, or undefined while the core has not sent it.
  row(index: number): MessageRow | undefined {
    return this.#rows[index - this.#first];
  }

  get held(): number {
    return this.#rows.length;
  }

  async #ask(): Promise<void> {
    this.#asking = true;
    try {
      while (this.#wanted && !this.#closed) {
        const shown = this.#wanted;
        this.#wanted = undefined;
        const batch = await this.#window(shown);
        if (batch && !this.#closed) this.#take(batch);
      }
    } catch (e) {
      if (!this.#closed) this.#failed(e instanceof Error ? e.message : String(e));
    } finally {
      this.#asking = false;
      if (this.#closed) this.#letGo();
    }
  }

  async #window(shown: RowsShown): Promise<ViewBatch | null> {
    if (this.#view !== undefined) return (await this.#client.showRows(this.#view, shown)).batch;
    const opened = await this.#client.openList(this.#list, shown);
    this.#view = opened.view;
    return opened.batch;
  }

  #take(batch: ViewBatch): void {
    const rows = Array.from({ length: batch.held_count }, (_, i) => this.row(batch.held_first + i));
    for (const range of batch.ranges) range.rows.forEach((row, i) => { rows[range.first + i - batch.held_first] = row; });
    this.total = batch.total;
    this.#first = batch.held_first;
    this.#rows = rows;
    this.#changed();
  }

  #letGo(): void {
    if (this.#view !== undefined) this.#client.closeView(this.#view).catch(() => undefined);
    this.#view = undefined;
  }
}
