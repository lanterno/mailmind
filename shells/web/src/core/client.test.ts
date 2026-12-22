// The client's handling of the core's answers, on lines mm-daemon sent for a one-message fixture (`just fixtures`, then
// mm-daemon). Each line is also written out as a Reply, so tsc fails if the contract's types stop matching what it sends.
import type { MailList } from "#contract/MailList";
import type { MessageRow } from "#contract/MessageRow";
import type { Reply } from "#contract/Reply";
import type { RowsShown } from "#contract/RowsShown";
import type { ViewBatch } from "#contract/ViewBatch";
import { describe, expect, test, vi } from "vitest";
import { CoreClient, Refused } from "./client";
import { DEMO_INBOX } from "./demo";
import { HeldList } from "./held-list";
import type { Transport } from "./transport";

const OPENED = `{"id":1,"kind":"opened","view":1,"batch":{"total":1,"held_first":0,"held_count":1,"ranges":[{"first":0,"rows":[{"key":1,"account":"work@example.test","folder":"INBOX","uid":1,"sender":"Greta Dorsey","sender_address":"greta.dorsey@field.example.test","sent_to":[],"sent_to_more":0,"subject":"Garden plot confirmed","snippet":"We are still waiting on two of the quotes. We are still waiting on two of the quotes.","date":1793490512,"when":"","unread":false,"flagged":false,"attachment":false,"junk":false,"thread":"","count":1,"thread_count":1,"whole":false,"needs_you":false,"reply_worthy":false,"action":"","summary":"","bucket":null}]}]},"sync":"done","leaves_out":{"snoozed":true,"muted":true}}`;
const SERVED = `{"id":2,"kind":"served","batch":null}`;
const NO_VIEW = `{"id":3,"kind":"refused","refusal":{"kind":"not_found","what":"this view"}}`;
const CLOSED = `{"id":4,"kind":"closed"}`;

const TYPED: Reply[] = [
  {
    id: 1,
    kind: "opened",
    view: 1,
    batch: {
      total: 1,
      held_first: 0,
      held_count: 1,
      ranges: [
        {
          first: 0,
          rows: [
            { key: 1, account: "work@example.test", folder: "INBOX", uid: 1, sender: "Greta Dorsey", sender_address: "greta.dorsey@field.example.test", sent_to: [], sent_to_more: 0, subject: "Garden plot confirmed", snippet: "We are still waiting on two of the quotes. We are still waiting on two of the quotes.", date: 1793490512, when: "", unread: false, flagged: false, attachment: false, junk: false, thread: "", count: 1, thread_count: 1, whole: false, needs_you: false, reply_worthy: false, action: "", summary: "", bucket: null },
          ],
        },
      ],
    },
    sync: "done",
    leaves_out: { snoozed: true, muted: true },
  },
  { id: 2, kind: "served", batch: null },
  { id: 3, kind: "refused", refusal: { kind: "not_found", what: "this view" } },
  { id: 4, kind: "closed" },
];

test("the typed samples are the lines the core sent", () => {
  expect([OPENED, SERVED, NO_VIEW, CLOSED].map((line) => JSON.parse(line))).toEqual(TYPED);
});

const TOP: RowsShown = { first: 0, count: 1 };

describe("CoreClient", () => {
  // A transport that hands out these lines, one to each line it is sent.
  const answering = (...answers: string[]) => {
    const sent: string[] = [];
    const transport: Transport = {
      answer: async (line) => {
        sent.push(line);
        return answers.shift()!;
      },
    };
    return { sent, client: new CoreClient(transport) };
  };

  test("sends requests the core reads, and reads its answers", async () => {
    const { sent, client } = answering(OPENED, SERVED);
    expect(await client.openList(DEMO_INBOX, TOP)).toMatchObject({ view: 1, batch: { total: 1 }, sync: "done" });
    expect(await client.showRows(1, TOP)).toMatchObject({ batch: null });
    // The same lines mm-app's wire tests send.
    expect(sent).toEqual([
      `{"id":1,"method":"open_list","params":{"list":{"kind":"inboxes","grouped":false},"shown":{"first":0,"count":1}}}`,
      `{"id":2,"method":"show_rows","params":{"view":1,"shown":{"first":0,"count":1}}}`,
    ]);
  });

  test("a refusal is thrown in the core's words", async () => {
    const { client } = answering(NO_VIEW);
    const refused = client.showRows(9, TOP);
    await expect(refused).rejects.toThrow(Refused);
    await expect(refused).rejects.toThrow("this view is not there");
  });

  test("an answer to another request is not taken for this one's", async () => {
    const { client } = answering(CLOSED);
    await expect(client.openList(DEMO_INBOX, TOP)).rejects.toThrow("the core answered another request");
  });
});

describe("HeldList", () => {
  const row = (key: number): MessageRow => ({
    key, account: "work@example.test", folder: "INBOX", uid: key, sender: `Sender ${key}`, sender_address: "", sent_to: [],
    sent_to_more: 0, subject: "", snippet: "", date: 0, when: "", unread: false, flagged: false, attachment: false, junk: false,
    thread: "", count: 1, thread_count: 1, whole: false, needs_you: false, reply_worthy: false, action: "", summary: "", bucket: null,
  });
  // A batch that sends rows from `first` and holds `held`.
  const batch = (first: number, count: number, held: [number, number]): ViewBatch => ({
    total: 100_000, held_first: held[0], held_count: held[1],
    ranges: [{ first, rows: Array.from({ length: count }, (_, i) => row(first + i)) }],
  });

  // A list on a client whose answers the test gives, in the order they were asked.
  function holding() {
    const asked: string[] = [];
    const answers: ((batch: ViewBatch | null) => void)[] = [];
    const client = {
      openList: (_: MailList, shown: RowsShown) => {
        asked.push(`open ${shown.first}`);
        return new Promise((done) => answers.push((batch) => done({ view: 7, batch, sync: "done" })));
      },
      showRows: (view: number, shown: RowsShown) => {
        asked.push(`show ${view} ${shown.first}`);
        return new Promise((done) => answers.push((batch) => done({ batch })));
      },
      closeView: async (view: number) => void asked.push(`close ${view}`),
    } as unknown as CoreClient;
    const changed = vi.fn(), failed = vi.fn();
    const list = new HeldList(client, DEMO_INBOX, changed, failed);
    const answer = async (batch: ViewBatch | null) => {
      answers.shift()!(batch);
      await new Promise((settled) => setTimeout(settled));
    };
    return { list, asked, answer, changed, failed };
  }
  const shown = (first: number): RowsShown => ({ first, count: 20 });

  test("opens with the first rows shown, keeps what the core says to hold, and drops the rest", async () => {
    const { list, asked, answer } = holding();
    list.show(shown(0));
    await answer(batch(0, 100, [0, 100]));
    expect(list.row(99)?.key).toBe(99);
    list.show(shown(80));      // the core sends only rows 100 to 150, and says to hold 30 to 150
    await answer(batch(100, 50, [30, 120]));
    expect([list.held, list.row(29), list.row(30)?.key, list.row(149)?.key, list.row(150)]).toEqual([120, undefined, 30, 149, undefined]);
    list.show(shown(90_000));  // a jump holds only the rows around it
    await answer(batch(89_950, 120, [89_950, 120]));
    expect([list.held, list.row(149), list.row(90_000)?.key]).toEqual([120, undefined, 90_000]);
    expect(asked).toEqual(["open 0", "show 7 80", "show 7 90000"]);
  });

  test("asks one window at a time, and of those shown meanwhile only the last", async () => {
    const { list, asked, answer } = holding();
    for (const first of [0, 20, 40, 60]) list.show(shown(first));
    expect(asked).toEqual(["open 0"]);
    await answer(batch(0, 100, [0, 100]));
    expect(asked).toEqual(["open 0", "show 7 60"]);
    await answer(null);        // it lacks nothing of them
    expect([list.held, list.total]).toEqual([100, 100_000]);
  });

  test("lets its view go once it is no longer shown, and only when nothing asked of it is still to come", async () => {
    const { list, asked, answer, changed } = holding();
    list.show(shown(0));
    list.close();
    expect(asked).toEqual(["open 0"]);
    await answer(batch(0, 100, [0, 100]));
    expect(asked).toEqual(["open 0", "close 7"]);
    expect(changed).not.toHaveBeenCalled();
  });

  test("says why its rows won't come", async () => {
    const failed = vi.fn();
    const client = { openList: async () => { throw new Refused({ kind: "storage", detail: "disk full" }); } } as unknown as CoreClient;
    new HeldList(client, DEMO_INBOX, vi.fn(), failed).show(shown(0));
    await vi.waitFor(() => expect(failed).toHaveBeenCalledWith("the store failed: disk full"));
  });
});
