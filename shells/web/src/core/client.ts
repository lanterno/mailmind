// The page's client of the core: each of the contract's calls the core answers here, as a request and its answer. It
// holds no mail and decides nothing about it. The types are the contract's own, which `just gen-api` writes for the page.
import type { Call } from "#contract/Call";
import type { MailList } from "#contract/MailList";
import type { OpenedList } from "#contract/OpenedList";
import type { Outcome } from "#contract/Outcome";
import type { Refusal } from "#contract/Refusal";
import type { Reply } from "#contract/Reply";
import type { Request } from "#contract/Request";
import type { RowsShown } from "#contract/RowsShown";
import type { ViewAnswer } from "#contract/ViewAnswer";
import type { Transport } from "./transport";

// The core's no. Its words never hold a person's data.
export class Refused extends Error {
  readonly refusal: Refusal;

  constructor(refusal: Refusal) {
    super(describe(refusal));
    this.refusal = refusal;
  }
}

function describe(refusal: Refusal): string {
  switch (refusal.kind) {
    case "key_does_not_fit":
      return "the database key opens nothing in this file";
    case "not_found":
      return `${refusal.what} is not there`;
    case "invalid":
      return `invalid request: ${refusal.detail}`;
    case "storage":
      return `the store failed: ${refusal.detail}`;
  }
}

export class CoreClient {
  readonly #transport: Transport;
  #next = 1;

  constructor(transport: Transport) {
    this.#transport = transport;
  }

  // Open a list as a view, with the rows shown first.
  async openList(list: MailList, shown: RowsShown): Promise<OpenedList> {
    const answer = await this.#call({ method: "open_list", params: { list, shown } });
    if (answer.kind !== "opened") throw another();
    return answer;
  }

  // Show other rows of a view: what the page lacks of them, and which to keep.
  async showRows(view: number, shown: RowsShown): Promise<ViewAnswer> {
    const answer = await this.#call({ method: "show_rows", params: { view, shown } });
    if (answer.kind !== "served") throw another();
    return answer;
  }

  async closeView(view: number): Promise<void> {
    await this.#call({ method: "close_view", params: { view } });
  }

  async #call(call: Call): Promise<Outcome> {
    const request: Request = { id: this.#next++, ...call };
    const reply = JSON.parse(await this.#transport.answer(JSON.stringify(request))) as Reply;
    if (reply.kind === "refused") throw new Refused(reply.refusal);
    if (reply.id !== request.id) throw another();
    return reply;
  }
}

const another = () => new Error("the core answered another request");
