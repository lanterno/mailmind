import { beforeEach, describe, expect, it, vi } from "vitest";
import { LIMITS } from "../../lib/api/limits.gen";
import { createStore } from "../../lib/store";
import { createComposing, type Answer, type Env, type Focus } from "./machine";

type Json = Answer;   // what a test reads off a request or an answer, field by field

function deferred<T>() {
  let resolve!: (v: T) => void, reject!: (e: unknown) => void;
  const promise = new Promise<T>((a, b) => { resolve = a; reject = b; });
  return { promise, resolve, reject };
}

const FROM = "ada@example.test";
// What the page says of a change read only refused, as the page's env gives it; and that refusal, as the client throws it.
const READ_ONLY = "Read only is on, so nothing was changed.";
const refusedReadOnly = () => Object.assign(new Error("MailMind is running read-only"), { status: 409, readOnly: true });
const flush = async () => { for (let i = 0; i < 12; i++) await Promise.resolve(); };

function setup(over: Partial<Env> = {}) {
  const calls: { path: string; body: Json }[] = [];
  const toasts: string[] = [], said: string[] = [], focused: Focus[] = [];
  let clock = 0;
  const answers = new Map<string, ((body: Json) => Json)[]>();
  const answer = (path: string, fn: (body: Json) => Json) => answers.set(path, [...(answers.get(path) ?? []), fn]);
  const env: Env = {
    createStore,
    post: vi.fn(async (path: string, body: unknown) => {
      calls.push({ path, body });
      const q = answers.get(path);
      if (q?.length) return q.shift()!(body);
      if (path === "/api/draft") return { ok: true, draft_id: 7 };
      if (path === "/api/send") return { ok: true, outbox_id: 9, recipients: 1, undo_seconds: 6 };
      if (path === "/api/outbox/cancel") return { ok: true };
      if (path === "/api/contacts/known") return { ok: true, thin: false, items: {} };
      return { ok: true };
    }),
    get: vi.fn(async () => ({ ok: true })),
    toast: (m) => void toasts.push(m),
    say: (m) => void said.push(m),
    readOnly: (e) => ((e as { readOnly?: unknown } | null)?.readOnly === true ? READ_ONLY : null),
    senders: () => [FROM],
    current: () => FROM,
    mine: () => new Set([FROM]),
    signature: () => "",
    tone: () => "balanced",
    ai: () => true,
    limits: LIMITS,
    focusHere: () => null,
    focusBack: (_w, fallback) => void focused.push(fallback),
    focus: (f) => void focused.push(f),
    pickFile: () => {},
    readFile: async () => "AAAA",
    prompt: () => "Spanish",
    selection: () => [0, 0],
    select: () => {},
    draftsChanged: () => {},
    foldersChanged: () => {},
    outboxChanged: () => {},
    sent: () => {},
    draftGone: () => {},
    now: () => 1_000_000,
    clock: () => clock,
    ...over,
  };
  const m = createComposing(env);
  const posted = (path: string) => calls.filter((c) => c.path === path).map((c) => c.body);
  return { m, env, calls, posted, toasts, said, focused, answer, tick: (ms: number) => { clock += ms; } };
}

beforeEach(() => {
  vi.useFakeTimers();
  return () => vi.useRealTimers();
});

describe("opening", () => {
  it("says so when nothing can send", () => {
    const { m, toasts } = setup({ senders: () => [] });
    expect(m.open()).toBeNull();
    expect(toasts[0]).toMatch(/No sending account/);
  });

  it("starts above the signature, and only a fresh message gets one", () => {
    const { m } = setup({ signature: () => "Ada" });
    expect(m.open()!.body).toBe("\n\n-- \nAda");
    expect(m.open({ noSig: true })!.body).toBe("");
    expect(m.open({ draftId: 3 })!.body).toBe("");
  });

  it("swaps the signature as From changes, and leaves one you edited", () => {
    const selected: number[][] = [];
    const { m } = setup({ signature: (e) => (e === "bea@example.test" ? "Bea" : e === "cy@example.test" ? "" : "Ada"), selection: () => [5, 99], select: (a, b) => void selected.push([a, b]) });
    const c = m.open()!;
    m.edit("body", `Hello${c.sigBlock}`);
    m.setFrom("bea@example.test");
    expect(c.body).toBe("Hello\n\n-- \nBea");
    expect(selected.at(-1)).toEqual([5, 5]);
    m.setFrom("cy@example.test");
    expect(c.body).toBe("Hello");
    m.setFrom("bea@example.test");
    expect(c.body).toBe("Hello\n\n-- \nBea");
    m.edit("body", "Hello\n\n-- \nBea, edited");
    m.setFrom("ada@example.test");
    expect(c.body).toBe("Hello\n\n-- \nBea, edited");
  });

  it("tracks the signature a reopened text ends with, and none it doesn't", () => {
    const { m } = setup({ signature: () => "Ada" });
    expect(m.open({ body: "hi\n\n-- \nAda" })!.sigBlock).toBe("\n\n-- \nAda");
    expect(m.open({ body: "hi" })!.sigBlock).toBe("");
  });

  it("isn't dirty until an edit, so Esc on a prefilled reply leaves no draft", async () => {
    const { m, posted } = setup();
    m.open({ mode: "reply", to: ["bea@example.test"], subject: "Re: x" });
    m.close();
    await flush();
    expect(posted("/api/draft")).toEqual([]);
  });
});

describe("saving", () => {
  it("won't litter Drafts with a signature and nothing else", async () => {
    const { m, posted, toasts } = setup({ signature: () => "Ada" });
    m.open();
    expect(await m.save()).toBeNull();
    expect(toasts).toEqual(["Nothing to save yet"]);
    expect(posted("/api/draft")).toEqual([]);
  });

  it("saves in turn, each naming the copy the last one left", async () => {
    const { m, env, posted } = setup();
    const first = deferred<Json>(), seen: Json[] = [];
    vi.mocked(env.post).mockImplementationOnce(async (_path: string, body: unknown) => {
      seen.push(body);
      return first.promise;
    });
    m.open();
    m.edit("subject", "one");
    const a = m.save(true);
    m.edit("subject", "two");
    const b = m.save(true);
    await flush();
    expect(seen.length).toBe(1);
    expect(seen[0].draft_id).toBeNull();
    expect(posted("/api/draft")).toEqual([]);   // the second waits for the first
    first.resolve({ ok: true, draft_id: 41 });
    await a;
    await b;
    const second = posted("/api/draft")[0];
    expect(second.subject).toBe("two");
    expect(second.draft_id).toBe(41);
  });

  it("stays dirty when an edit landed during the save", async () => {
    const { m, env } = setup();
    const gate = deferred<Json>();
    vi.mocked(env.post).mockImplementationOnce(() => gate.promise);
    const c = m.open()!;
    m.edit("subject", "one");
    const saved = m.save(true);
    m.edit("subject", "one more");
    gate.resolve({ ok: true, draft_id: 1 });
    await saved;
    expect(c.dirty).toBe(true);
    const again = m.save(true);
    await again;
    expect(c.dirty).toBe(false);
  });

  it("clears dirty when nothing moved, and shows when it saved", async () => {
    const { m } = setup();
    const c = m.open()!;
    m.edit("body", "hello");
    await m.save(true);
    expect(c.dirty).toBe(false);
    expect(c.savedLine).toMatch(/^Saved /);
    expect(c.draftId).toBe(7);
  });

  it("replaces an older Saved when one fails", async () => {
    const { m, answer } = setup();
    const c = m.open()!;
    m.edit("body", "hello");
    await m.save(true);
    answer("/api/draft", () => { throw new Error("nope"); });
    m.edit("body", "hello again");
    expect(await m.save(true)).toBe(false);
    expect(c.savedLine).toBe("Not saved");
    expect(c.dirty).toBe(true);
  });

  it("commits a half-typed address to a chip", async () => {
    const { m, posted } = setup();
    m.open();
    m.setTyped("to", "bea@example.test");
    await m.save(true);
    expect(posted("/api/draft")[0].to).toEqual(["bea@example.test"]);
    expect(m.view.get()!.typed.to).toBe("");
  });

  it("adopts a forward's files at its first save, so the server stops adding them", async () => {
    const { m, answer, posted } = setup();
    const file = { filename: "a.pdf", content_type: "application/pdf", size: 3, b64: "AAA" };
    answer("/api/draft", () => ({ ok: true, draft_id: 5, resume: { in_reply_to: "<x@y>", references: "<x@y>", tail_text: "\n\nquoted" }, files: [file] }));
    const c = m.open({ mode: "forward", fwdAttach: 1, origKey: 3, subject: "Fwd: x" })!;
    m.edit("body", "see this");
    await m.save(true);
    expect(c.fwdAttach).toBe(0);
    expect(c.attachments).toEqual([file]);
    m.edit("body", "see this too");
    await m.save(true);
    const second = posted("/api/draft")[1];
    expect(second.resume.tail_text).toBe("\n\nquoted");
    expect(second.attachments).toEqual([{ filename: "a.pdf", content_type: "application/pdf", b64: "AAA" }]);
  });

  it("says an autosave is one, and from the second save on names the version it saw", async () => {
    const { m, answer, posted } = setup();
    answer("/api/draft", () => ({ ok: true, draft_id: 7, version: 1, pushed: false }));
    m.open();
    m.edit("body", "hello");
    await vi.advanceTimersByTimeAsync(8000);
    const [first] = posted("/api/draft");
    expect(first.autosave).toBe(true);
    expect(first.base_version).toBeUndefined();
    answer("/api/draft", () => ({ ok: true, draft_id: 7, version: 2, pushed: true }));
    m.edit("body", "hello again");
    await m.save();
    const second = posted("/api/draft")[1];
    expect(second.autosave).toBeUndefined();
    expect(second.base_version).toBe(1);
  });

  it("stops at a save it never saw, and only a save someone asks for overwrites it", async () => {
    const { m, answer, posted, toasts } = setup();
    answer("/api/draft", () => ({ ok: true, draft_id: 7, version: 1, pushed: true }));
    const c = m.open()!;
    m.edit("body", "one");
    await m.save(true);
    const conflict = () => { throw Object.assign(new Error("This draft changed in another window."), { status: 409 }); };
    answer("/api/draft", conflict);
    m.edit("body", "two");
    expect(await m.save()).toBe(false);
    expect(c.conflict).toBe(true);
    expect(c.savedLine).toBe("Changed in another window");
    expect(toasts.at(-1)).toContain("Save again");
    m.edit("body", "three");
    await vi.advanceTimersByTimeAsync(8000);
    expect(posted("/api/draft").length).toBe(2);           // autosave leaves it be
    answer("/api/draft", conflict);
    expect(await m.save(true)).toBe(false);                // so does a close, which nobody watches
    expect(posted("/api/draft")[2].base_version).toBe(1);
    answer("/api/draft", () => ({ ok: true, draft_id: 7, version: 3, pushed: true }));
    expect(await m.save()).toBe(true);
    expect(posted("/api/draft")[3].base_version).toBeUndefined();
    expect(c.conflict).toBe(false);
    expect(c.version).toBe(3);
  });

  it("tells the tray when a save someone asked for waits for its server", async () => {
    const { m, env, answer } = setup();
    const told = vi.spyOn(env, "outboxChanged");
    answer("/api/draft", () => ({ ok: true, draft_id: 7, version: 1, pushed: false }));
    m.open();
    m.edit("body", "one");
    await vi.advanceTimersByTimeAsync(8000);
    expect(told).not.toHaveBeenCalled();                   // an autosave always waits
    answer("/api/draft", () => ({ ok: true, draft_id: 7, version: 2, pushed: false }));
    m.edit("body", "two");
    await m.save();
    expect(told).toHaveBeenCalledTimes(1);
  });

  it("autosaves what changed, not what didn't, and not during a save", async () => {
    const { m, posted } = setup();
    const c = m.open()!;
    await vi.advanceTimersByTimeAsync(8000);
    expect(posted("/api/draft")).toEqual([]);
    m.edit("body", "hello");
    await vi.advanceTimersByTimeAsync(8000);
    expect(posted("/api/draft").length).toBe(1);
    expect(c.dirty).toBe(false);
    await vi.advanceTimersByTimeAsync(8000);
    expect(posted("/api/draft").length).toBe(1);
  });

  it("autosave leaves a half-typed address where it is, and closing takes it", async () => {
    const { m, posted } = setup();
    m.open({ subject: "x" });
    m.setTyped("to", "bea@exam");
    await vi.advanceTimersByTimeAsync(8000);
    expect(m.view.get()!.typed.to).toBe("bea@exam");
    expect(posted("/api/draft")[0].to).toEqual([]);
    m.setTyped("to", "bea@example.test");
    m.close();
    await flush();
    expect(posted("/api/draft").at(-1).to).toEqual(["bea@example.test"]);
  });

  it("stops autosaving once closed", async () => {
    const { m, posted } = setup();
    m.open();
    m.edit("body", "hello");
    m.close(true);
    await vi.advanceTimersByTimeAsync(20000);
    expect(posted("/api/draft")).toEqual([]);
  });
});

describe("closing and discarding", () => {
  it("saves a dirty composer as it closes", async () => {
    const { m, posted, toasts } = setup();
    m.open();
    m.edit("body", "hello");
    m.close();
    expect(m.view.get()).toBeNull();
    await flush();
    expect(posted("/api/draft").length).toBe(1);
    expect(toasts).toContain("Saved to Drafts");
  });

  it("keeps the words a click away when the closing save fails", async () => {
    const { m, answer } = setup();
    answer("/api/draft", () => { throw new Error("no"); });
    m.open({ subject: "keep me" });
    m.edit("body", "my words");
    m.close();
    await flush();
    const f = m.float.get();
    expect(f?.kind).toBe("failed");
    if (f?.kind !== "failed") return;
    f.edit();
    await flush();
    const c = m.view.get()!;
    expect(c.body).toBe("my words");
    expect(c.subject).toBe("keep me");
    expect(c.dirty).toBe(true);
    expect(m.float.get()).toBeNull();
  });

  it("waits for a save before discarding, so its copy doesn't stay behind", async () => {
    const { m, env, posted } = setup();
    const gate = deferred<Json>();
    vi.mocked(env.post).mockImplementationOnce(() => gate.promise);
    m.open();
    m.edit("body", "hello");
    void m.save(true);
    const gone = m.discard();
    await flush();
    expect(posted("/api/draft")).toEqual([]);
    gate.resolve({ ok: true, draft_id: 12 });
    await gone;
    expect(posted("/api/draft")).toEqual([{ draft_id: 12, delete: true }]);
    expect(m.view.get()).toBeNull();
  });

  it("says so when read only refuses to take a discarded draft's copy off its server, which stays a draft", async () => {
    const { m, answer, toasts } = setup();
    answer("/api/draft", () => { throw refusedReadOnly(); });
    m.open({ draftId: 3 });
    await m.discard();
    expect(toasts).toEqual([READ_ONLY]);
    expect(m.view.get()).toBeNull();
  });

  it("makes room by saving first, and stays open if that fails", async () => {
    const { m, answer } = setup();
    const c = m.open()!;
    m.edit("body", "hello");
    answer("/api/draft", () => { throw new Error("no"); });
    let opened = false;
    expect(await m.makeRoom(() => { opened = true; })).toBe(false);
    expect(opened).toBe(false);
    expect(m.view.get()!.id).toBe(c.id);
    expect(await m.makeRoom(() => { opened = true; })).toBe(true);
    expect(opened).toBe(true);
    expect(m.view.get()).toBeNull();
  });
});

describe("the send-time check", () => {
  const person = "bea@example.test";

  it("holds a send with nobody to send it to, and offers no way past", () => {
    const { m, posted } = setup();
    m.open({ subject: "x" });
    m.send();
    expect(m.view.get()!.guard!.hard).toBe(true);
    expect(m.view.get()!.guard!.keys).toEqual(["norcpt"]);
    expect(posted("/api/send")).toEqual([]);
  });

  it("names a chip that isn't an address, and puts it back in the input to fix", () => {
    const { m, focused } = setup();
    m.open({ subject: "x" });
    m.commitChip("to", "not an address");
    m.send();
    expect(m.view.get()!.guard!.lines[0]!.key).toBe("bad");
    m.guardFix("bad", "to");
    const c = m.view.get()!;
    expect(c.to).toEqual([]);
    expect(c.typed.to).toBe("not an address");
    expect(focused.at(-1)).toEqual({ field: "to" });
  });

  it("marks a reopened draft's chip that isn't an address as a typed one is, and holds Send on it", async () => {
    const { m, answer, posted } = setup();
    answer("/api/draft/resume", () => ({ ok: true, mode: "new", account: FROM, draft_id: 4, subject: "Plans", to: [person, "bob@example"], cc: ["Cy <cy@example.test>"], bcc: ["nobody"], text: "hi", tail_text: "", participants: [], files: [] }));
    await m.editDraft(null, 4);
    const c = m.view.get()!;
    expect(c.to).toEqual([{ v: person, bad: false }, { v: "bob@example", bad: true }]);
    expect(c.cc).toEqual([{ v: "Cy <cy@example.test>", bad: false }]);
    expect(c.bcc).toEqual([{ v: "nobody", bad: true }]);
    m.send();
    const guard = m.view.get()!.guard!;
    expect(guard.hard).toBe(true);
    expect(guard.lines[0]!.key).toBe("bad");
    expect(guard.lines[0]!.text).toContain("“bob@example” isn’t a valid address. 1 more needs fixing too.");
    expect(posted("/api/send")).toEqual([]);
  });

  it("takes the addresses a reply's original names as they are", async () => {
    const { m } = setup();
    m.open({ mode: "reply", to: ["root@localhost"], subject: "Re: x" });
    expect(m.view.get()!.to).toEqual([{ v: "root@localhost", bad: false }]);
  });

  it("asks about an empty subject, won't confirm before it arms, and sends after", async () => {
    const { m, posted, tick } = setup();
    m.open({ to: [person] });
    m.edit("body", "hello");
    m.send();
    expect(m.view.get()!.guard!.keys).toEqual(["subject"]);
    m.confirmGuard();
    expect(posted("/api/send")).toEqual([]);
    tick(800);
    m.confirmGuard(true);   // a held key never confirms
    expect(posted("/api/send")).toEqual([]);
    m.confirmGuard();
    expect(m.view.get()).toBeNull();
    await flush();
    expect(posted("/api/send").length).toBe(1);
  });

  it("any edit retires the check, and Send asks again", () => {
    const { m } = setup();
    m.open({ to: [person] });
    m.send();
    expect(m.view.get()!.guard).not.toBeNull();
    m.edit("body", "hello");
    expect(m.view.get()!.guard).toBeNull();
  });

  it("Keep editing puts focus back where it was", () => {
    const { m, focused } = setup({ focusHere: () => "here" });
    m.open({ to: [person] });
    m.send();
    m.dismissGuard();
    expect(m.view.get()!.guard).toBeNull();
    expect(focused.at(-1)).toBe("body");   // the fallback the test's focusBack records
  });

  it("asks again when something changed under an armed check", () => {
    const { m, tick, said } = setup();
    const c = m.open({ to: [person] })!;
    m.send();
    tick(800);
    c.subject = "x";
    c.body = "see attached";   // as an AI edit lands: no keystroke retired the check
    m.confirmGuard();
    expect(said.at(-1)).toMatch(/^Something changed\./);
    expect(m.view.get()!.guard!.keys).toEqual(["attach"]);
  });

  it("trimming a reply-all's Cc makes it a plain reply", () => {
    const many = ["a", "b", "c", "d", "e", "f"].map((x) => `${x}@example.test`);
    const { m, said } = setup();
    m.open({ mode: "replyall", to: [person], cc: many, autoCc: many, subject: "Re: x", subject0: "Re: x" });
    m.edit("body", "hello");
    m.send();
    expect(m.view.get()!.guard!.keys).toContain("fanout");
    m.guardFix("trim");
    const c = m.view.get()!;
    expect(c.mode).toBe("reply");
    expect(c.cc).toEqual([]);
    expect(said.at(-1)).toMatch(/^Removed 6 people\. This reply goes to 1 person\./);
  });
});

describe("an address one typo from someone you write to", () => {
  const typo = (near = "john@example.test") => (b: Json) => ({ ok: true, thin: false, items: Object.fromEntries(b.addrs.map((a: string) => [a, { known: false, self: false, near }])) });

  it("holds the send, and the fix takes the address it reads as", async () => {
    const { m, answer, posted, focused, said } = setup();
    answer("/api/contacts/known", typo());
    m.open({ subject: "Plans" });
    m.commitChip("to", "Jon <jon@example.test>");
    await vi.advanceTimersByTimeAsync(200);
    m.send();
    const g = m.view.get()!.guard!;
    expect(g.keys).toEqual(["near"]);
    expect(posted("/api/send")).toEqual([]);
    expect(g.lines[0]!.text).toMatch(/^“jon@example.test” is one typo away from john@example.test/);
    m.guardFix(g.lines[0]!.fix!.kind, undefined, g.lines[0]!.fix!.swap);
    const c = m.view.get()!;
    expect(c.guard).toBeNull();
    expect(c.to.map((x) => x.v)).toEqual(["Jon <john@example.test>"]);
    expect(c.dirty).toBe(true);
    expect(focused.at(-1)).toBe("send");
    expect(said.at(-1)).toBe("Changed to john@example.test.");
    m.send();
    await flush();
    expect(posted("/api/send").length).toBe(1);
  });

  it("goes on Send anyway, and an Undo doesn't ask about it again", async () => {
    const { m, answer, posted, tick } = setup();
    answer("/api/contacts/known", typo());
    m.open({ subject: "Plans", to: ["jon@example.test"] });
    await vi.advanceTimersByTimeAsync(200);
    m.send();
    expect(m.view.get()!.guard!.keys).toEqual(["near"]);
    tick(800);
    m.confirmGuard();
    await flush();
    expect(posted("/api/send").length).toBe(1);
    const f = m.float.get();
    if (f?.kind !== "countdown") throw new Error("no countdown");
    answer("/api/contacts/known", typo());
    f.undo();
    await flush();
    await vi.advanceTimersByTimeAsync(200);
    m.send();
    await flush();
    expect(posted("/api/send").length).toBe(2);
  });

  it("asks again about someone not waved through before", async () => {
    const { m, answer, tick } = setup();
    answer("/api/contacts/known", typo());
    m.open({ subject: "Plans", to: ["jon@example.test"] });
    await vi.advanceTimersByTimeAsync(200);
    m.send();
    tick(800);
    m.confirmGuard();
    await flush();
    const f = m.float.get();
    if (f?.kind !== "countdown") throw new Error("no countdown");
    f.undo();
    await flush();
    answer("/api/contacts/known", typo("kate@example.test"));
    m.commitChip("cc", "kat@example.test");
    await vi.advanceTimersByTimeAsync(200);
    m.send();
    expect(m.view.get()!.guard!.keys).toEqual(["near"]);
  });
});

describe("a reply its Reply-To sends elsewhere", () => {
  const away = "desk@elsewhere.example.test", bo = "bo@example.test", copy = { key: 5, folder: "INBOX", uid: 2 };
  const mail = { get: vi.fn(async () => ({ account: FROM, subject: "Plans", from_addr: bo, reply_to: `Plans Desk <${away}>`, to: FROM, text: "" })) };
  const verdict = (known: boolean) => (b: Json) => ({ ok: true, thin: false, items: Object.fromEntries(b.addrs.map((a: string) => [a, { known, self: false }])) });

  it("goes to a stranger only after the check, and the fix turns it back to the sender", async () => {
    const { m, answer, posted, focused } = setup(mail);
    answer("/api/contacts/known", verdict(false));
    await m.reply(copy);
    await vi.advanceTimersByTimeAsync(200);
    m.edit("body", "ok");
    m.send();
    const g = m.view.get()!.guard!;
    expect(g.keys).toEqual(["redirect"]);
    expect(g.lines[0]!.text).toBe(`Replies go to ${away}, not to the sender, ${bo}.`);
    expect(posted("/api/send")).toEqual([]);
    m.guardFix(g.lines[0]!.fix!.kind, undefined, g.lines[0]!.fix!.swap);
    expect(m.view.get()!.to.map((x) => x.v)).toEqual([bo]);
    expect(focused.at(-1)).toBe("send");
    m.send();
    await flush();
    expect(posted("/api/send")[0].to).toEqual([bo]);
  });

  it("doesn't hold a reply to someone known, and doesn't ask again once waved through", async () => {
    const known = setup(mail);
    known.answer("/api/contacts/known", verdict(true));
    await known.m.reply(copy);
    await vi.advanceTimersByTimeAsync(200);
    known.m.edit("body", "ok");
    known.m.send();
    await flush();
    expect(known.posted("/api/send").length).toBe(1);

    const { m, answer, posted, tick } = setup(mail);
    answer("/api/contacts/known", verdict(false));
    await m.reply(copy);
    await vi.advanceTimersByTimeAsync(200);
    m.edit("body", "ok");
    m.send();
    tick(800);
    m.confirmGuard();
    await flush();
    expect(posted("/api/send").length).toBe(1);
    const f = m.float.get();
    if (f?.kind !== "countdown") throw new Error("no countdown");
    answer("/api/contacts/known", verdict(false));
    f.undo();
    await flush();
    await vi.advanceTimersByTimeAsync(200);
    expect(m.view.get()!.redirect).toEqual({ to: away, sender: bo });
    m.send();
    await flush();
    expect(posted("/api/send").length).toBe(2);
  });

  it("is checked on a reply reopened from Drafts too", async () => {
    const { m, answer, posted } = setup();
    answer("/api/draft/resume", () => ({ ok: true, mode: "reply", account: FROM, subject: "Re: Plans", to: [away], cc: [], bcc: [], text: "ok", tail_text: "", in_reply_to: "<x@y>", references: "", original_key: 5, participants: [bo], files: [], reply_to: `Plans Desk <${away}>`, original_from: bo }));
    answer("/api/contacts/known", verdict(false));
    await m.editDraft(copy);
    await vi.advanceTimersByTimeAsync(200);
    m.send();
    expect(m.view.get()!.guard!.keys).toEqual(["redirect"]);
    expect(posted("/api/send")).toEqual([]);
  });
});

describe("sending", () => {
  const person = "bea@example.test";
  const ready = (m: ReturnType<typeof setup>["m"]) => {
    m.open({ to: [person], subject: "Hello" });
    m.edit("body", "hello");
    return m.view.get()!;
  };

  it("closes before anything is awaited, so a second press does nothing", async () => {
    const { m, posted } = setup();
    ready(m);
    m.send();
    expect(m.view.get()).toBeNull();
    m.send();
    await flush();
    expect(posted("/api/send").length).toBe(1);
  });

  it("names the copy a save in flight leaves", async () => {
    const { m, env, posted } = setup();
    const gate = deferred<Json>();
    vi.mocked(env.post).mockImplementationOnce(() => gate.promise);
    ready(m);
    void m.save(true);
    m.send();
    await flush();
    expect(posted("/api/send")).toEqual([]);
    gate.resolve({ ok: true, draft_id: 77 });
    await flush();
    expect(posted("/api/send")[0].draft_id).toBe(77);
  });

  it("sends a Later time and says so, with no Undo countdown", async () => {
    const { m, posted } = setup();
    ready(m);
    m.send(1_000_000 + 3600);
    await flush();
    expect(posted("/api/send")[0].send_after).toBe(1_000_000 + 3600);
    expect(m.float.get()?.kind).toBe("done");
  });

  it("saves a Later send's draft first, and the send names the copy it left", async () => {
    const { m, calls, posted } = setup();
    ready(m);
    m.send(1_000_000 + 3600);
    await flush();
    expect(calls.map((c) => c.path).filter((p) => p !== "/api/contacts/known")).toEqual(["/api/draft", "/api/send"]);
    expect(posted("/api/draft")[0].autosave).toBeUndefined();   // a save asked for: it goes to the server now
    expect(posted("/api/send")[0].draft_id).toBe(7);
  });

  it("sends at once with no save of its own", async () => {
    const { m, posted } = setup();
    ready(m);
    m.send();
    await flush();
    expect(posted("/api/draft")).toEqual([]);
  });

  it("counts the server's window with an Undo, and Undo brings the words back", async () => {
    const { m, posted, toasts } = setup();
    ready(m);
    m.send();
    await flush();
    const f = m.float.get();
    expect(f).toMatchObject({ kind: "countdown", left: 6 });
    if (f?.kind !== "countdown") return;
    vi.advanceTimersByTime(3000);
    expect(m.float.get()).toMatchObject({ kind: "countdown", left: 3 });
    f.undo();
    await flush();
    expect(posted("/api/outbox/cancel")).toEqual([{ id: 9 }]);
    const c = m.view.get()!;
    expect(c.body).toBe("hello");
    expect(c.to.map((x) => x.v)).toEqual([person]);
    expect(c.dirty).toBe(true);
    expect(toasts).toContain("Send undone");
  });

  it("says too late when the server refuses the Undo with a 409, and Sent when it doesn't answer", async () => {
    for (const [thrown, text] of [[{ status: 409, message: "too late to cancel" }, "✓ Sent — too late to undo"], [new Error("offline"), "✓ Sent"]] as const) {
      const { m, answer } = setup();
      ready(m);
      m.send();
      await flush();
      const f = m.float.get();
      if (f?.kind !== "countdown") throw new Error("no countdown");
      answer("/api/outbox/cancel", () => { throw thrown; });
      f.undo();
      await flush();
      expect(m.float.get()).toMatchObject({ kind: "done", text });
      expect(m.view.get()).toBeNull();
    }
  });

  it("keeps the message a click away when the send fails", async () => {
    const { m, answer } = setup();
    answer("/api/send", () => { throw new Error("offline"); });
    ready(m);
    m.send();
    await flush();
    const f = m.float.get();
    expect(f).toMatchObject({ kind: "failed", text: "Send failed — offline" });
    if (f?.kind !== "failed") return;
    f.edit();
    await flush();
    expect(m.view.get()!.body).toBe("hello");
    expect(m.float.get()).toBeNull();
  });

  it("brings a send read only refused back to its composer, and says so", async () => {
    const { m, answer, toasts, posted } = setup();
    answer("/api/send", () => { throw refusedReadOnly(); });
    ready(m);
    m.send();
    await flush();
    expect(toasts).toContain(READ_ONLY);
    const c = m.view.get()!;
    expect([c.to.map((r) => r.v), c.subject, c.body]).toEqual([[person], "Hello", "hello"]);
    expect(m.float.get()).toBeNull();
    expect(c.dirty).toBe(true);                         // closed, it is saved: a draft read only keeps on this Mac
    expect(posted("/api/outbox/cancel")).toEqual([]);   // nothing went, so there is nothing to take back
  });

  it("keeps a send read only refused a click away when another composer opened meanwhile", async () => {
    const { m, answer, toasts } = setup();
    const gate = deferred<Json>();
    answer("/api/send", () => gate.promise);
    ready(m);
    m.send();
    m.open({ to: ["cy@example.test"], subject: "Another" });
    gate.reject(refusedReadOnly());
    await flush();
    expect(toasts).toContain(READ_ONLY);
    expect(m.view.get()!.subject).toBe("Another");     // what is being written stays
    const f = m.float.get();
    expect(f).toMatchObject({ kind: "failed", text: READ_ONLY });
    if (f?.kind !== "failed") return;
    m.close(true);
    f.edit();
    await flush();
    expect(m.view.get()!.body).toBe("hello");
  });

  it("doesn't ask again after an Undo for what you already waved through", async () => {
    const { m, tick } = setup();
    m.open({ to: [person] });
    m.edit("body", "hello");
    m.send();
    tick(800);
    m.confirmGuard();
    await flush();
    const f = m.float.get();
    if (f?.kind !== "countdown") throw new Error("no countdown");
    f.undo();
    await flush();
    m.send();
    expect(m.view.get()).toBeNull();
  });
});

describe("new to you", () => {
  it("asks once for every queued address, and marks only who is new", async () => {
    const { m, answer, posted } = setup();
    answer("/api/contacts/known", (b) => ({ ok: true, thin: false, items: Object.fromEntries(b.addrs.map((a: string) => [a, { known: a.startsWith("old"), self: false }])) }));
    m.open();
    m.commitChip("to", "new@example.test, old@example.test");
    await vi.advanceTimersByTimeAsync(200);
    expect(posted("/api/contacts/known").length).toBe(1);
    const c = m.view.get()!;
    expect(m.isNew(c, "new@example.test")).toBe(true);
    expect(m.isNew(c, "old@example.test")).toBe(false);
  });

  it("marks nobody on an archive too thin to say", async () => {
    const { m, answer } = setup();
    answer("/api/contacts/known", () => ({ ok: true, thin: true, items: { "new@example.test": { known: false, self: false } } }));
    m.open();
    m.commitChip("to", "new@example.test");
    await vi.advanceTimersByTimeAsync(200);
    expect(m.isNew(m.view.get()!, "new@example.test")).toBe(false);
  });

  it("never asks about a tag of your own address, and doesn't call it new", async () => {
    const { m, posted } = setup();
    m.open();
    m.commitChip("to", "ada+news@example.test");
    await vi.advanceTimersByTimeAsync(200);
    expect(posted("/api/contacts/known")).toEqual([]);
    expect(m.isNew(m.view.get()!, "ada+news@example.test")).toBe(false);
  });

  it("takes a tag the server calls yours as yours", async () => {
    const { m, answer } = setup({ mine: () => new Set(["bea@example.test"]) });
    answer("/api/contacts/known", () => ({ ok: true, thin: false, items: { "x+y@alias.example.test": { known: true, self: true } } }));
    m.open();
    m.commitChip("to", "x+y@alias.example.test");
    await vi.advanceTimersByTimeAsync(200);
    expect(m.isNew(m.view.get()!, "x+y@alias.example.test")).toBe(false);
  });

  it("never asks about the thread's own people", async () => {
    const { m, posted } = setup();
    m.open({ participants: ["Bea@example.test"], to: ["bea@example.test"] });
    await vi.advanceTimersByTimeAsync(200);
    expect(posted("/api/contacts/known")).toEqual([]);
  });
});

describe("files", () => {
  const file = (name: string, size: number) => ({ name, size, type: "text/plain" }) as File;

  it("holds a send while a file is still being read", async () => {
    const gate = deferred<string>();
    const { m } = setup({ readFile: () => gate.promise });
    m.open({ to: ["bea@example.test"], subject: "x" });
    m.addFiles([file("a.txt", 3)]);
    m.send();
    expect(m.view.get()!.guard!.keys).toContain("reading");
    gate.resolve("AAA");
    await flush();
    const c = m.view.get()!;
    expect(c.attachments[0]).toMatchObject({ filename: "a.txt", b64: "AAA" });
    expect(c.guard).toBeNull();
    expect(c.dirty).toBe(true);
  });

  it("refuses what would pass the server's limit, and says what that is", () => {
    const { m, toasts } = setup({ limits: { ...LIMITS, attach_bytes: 10 * 1024 * 1024 } });
    m.open();
    m.addFiles([file("small.bin", 9 * 1024 * 1024), file("big.bin", 2 * 1024 * 1024)]);
    expect(toasts).toEqual(["Attachments too large (10 MB max)"]);
    expect(m.view.get()!.attachments.length + m.view.get()!.reading.size).toBe(1);
  });

  it("holds the attachments to the server's limit, as it words it", () => {
    const { m, toasts } = setup();
    m.open();
    m.addFiles([file("big.bin", LIMITS.attach_bytes + 1)]);
    expect(toasts).toEqual([`Attachments too large (${LIMITS.attach_bytes / 1048576} MB max)`]);
  });
});

describe("forwarding", () => {
  const copy = { key: 5, folder: "INBOX", uid: 2 };
  const reading = (attachments: Json[]) => ({ get: vi.fn(async () => ({ account: FROM, subject: "x", text: "", attachments })) });

  it("takes along what the server says travels, and no more", async () => {
    const { m } = setup(reading([{ travels: false, size: 3 }, { travels: true, size: 2 }]));
    expect((await m.forward(copy))!.fwdAttach).toBe(1);
  });

  it("still asks about \"see attached\" on a forward whose parts all stay behind", async () => {
    const { m } = setup(reading([{ travels: false, size: 3 }]));
    await m.forward(copy);
    m.commitChip("to", "bea@example.test");
    m.edit("subject", "Fwd: x");
    m.edit("body", "see attached");
    m.send();
    expect(m.view.get()!.guard!.keys).toEqual(["attach"]);
  });

  it("stays quiet when one of the forward's files does travel", async () => {
    const { m, posted } = setup(reading([{ travels: true, size: 3 }]));
    await m.forward(copy);
    m.commitChip("to", "bea@example.test");
    m.edit("subject", "Fwd: x");
    m.edit("body", "see attached");
    m.send();
    await flush();
    expect(posted("/api/send").length).toBe(1);
  });
});

describe("from the mail", () => {
  const mail = { ok: true, account: FROM, subject: "Lunch", from_addr: "bea@example.test", from_name: "Bea", to: "ada@example.test, cy@example.test", cc: "", text: "soon?", date: "today" };

  it("replies to the sender, and reply all copies the rest but you", async () => {
    const asked: string[] = [];
    const { m } = setup({ get: async (p: string) => { asked.push(p); return mail; } });
    const c = (await m.reply({ key: 5, folder: "INBOX", uid: 2 }))!;
    expect(c.to.map((x) => x.v)).toEqual(["bea@example.test"]);
    expect(c.cc).toEqual([]);
    expect(c.subject).toBe("Re: Lunch");
    expect(c.origKey).toBe(5);
    expect(asked.filter((p) => p !== "/api/snippets")).toEqual(["/api/message/body?key=5&folder=INBOX&uid=2"]);
    const d = (await m.reply({ key: 5, folder: "INBOX", uid: 2 }, true))!;
    expect(d.cc.map((x) => x.v)).toEqual(["cy@example.test"]);
    expect(d.autoCc).toEqual(["cy@example.test"]);
  });

  it("goes back to the reply being written on Reply again, and saves it before anything else opens", async () => {
    const LUNCH = { key: 5, folder: "INBOX", uid: 2 };
    const { m, posted, focused } = setup({ get: async () => mail });
    const c = (await m.reply(LUNCH))!;
    m.edit("body", "Thursday suits me.");
    focused.length = 0;
    expect((await m.reply(LUNCH))!.id).toBe(c.id);
    expect(focused).toEqual(["body"]);
    expect(posted("/api/draft")).toEqual([]);
    const next = m.open()!;
    expect(next.id).not.toBe(c.id);
    await vi.waitFor(() => expect(posted("/api/draft").map((d: Json) => d.text ?? d.body)).toEqual(["Thursday suits me."]));
    expect(m.view.get()!.id).toBe(next.id);
  });

  describe("a message with a reply saved to it", () => {
    const LUNCH = { key: 5, folder: "INBOX", uid: 2 };
    const saved = (reply_draft: Json) => async (p: string) => (p.startsWith("/api/message/body") ? { ...mail, reply_draft } : { ok: true });
    const reopened = { ok: true, draft_id: 4, version: 3, account: FROM, mode: "reply", subject: "Re: Lunch", to: ["bea@example.test"], cc: [], bcc: [], text: "Thursday suits me.", tail_text: "\n\nsoon?", in_reply_to: "<l@b>", references: "<l@b>", original_key: 5, participants: [], files: [] };

    it("opens it with its words, by its id, on Reply and on Reply All, and saves nothing until an edit", async () => {
      for (const all of [false, true]) {
        const { m, answer, posted } = setup({ get: saved({ draft_id: 4, in_drafts: null, more: 0 }) });
        answer("/api/draft/resume", () => reopened);
        const c = (await m.reply(LUNCH, all))!;
        expect(posted("/api/draft/resume")).toEqual([{ draft_id: 4 }]);
        expect([c.draftId, c.version, c.body, c.origKey, c.dirty, c.note]).toEqual([4, 3, "Thursday suits me.", 5, false, ""]);
        expect(c.to.map((x) => x.v)).toEqual(["bea@example.test"]);
        expect(posted("/api/draft")).toEqual([]);
      }
    });

    it("opens another app's by its copy in Drafts, and says how many more there are", async () => {
      const { m, answer, posted, said } = setup({ get: saved({ draft_id: null, in_drafts: { key: 8, folder: "Drafts", uid: 3 }, more: 2 }) });
      answer("/api/draft/resume", () => reopened);
      const c = (await m.reply(LUNCH))!;
      expect(posted("/api/draft/resume")).toEqual([{ key: 8, folder: "Drafts", uid: 3 }]);
      expect(c.note).toBe("There are 2 more draft replies to this message in Drafts.");
      expect(said).toContain(c.note);
    });

    it("starts a new reply when the saved one has gone since", async () => {
      const changed = vi.fn();
      const { m, answer } = setup({ get: saved({ draft_id: 4, in_drafts: null, more: 0 }), draftsChanged: changed });
      answer("/api/draft/resume", () => { throw Object.assign(new Error("That draft is no longer in Drafts."), { status: 404 }); });
      const c = (await m.reply(LUNCH))!;
      expect([c.draftId, c.subject, c.origKey]).toEqual([null, "Re: Lunch", 5]);
      expect(changed).toHaveBeenCalled();
    });

    it("says it is waiting in Drafts when it can't open, and never opens an empty reply over it", async () => {
      const { m, answer, toasts, said } = setup({ get: saved({ draft_id: 4, in_drafts: null, more: 0 }) });
      answer("/api/draft/resume", () => { throw Object.assign(new Error("Couldn’t load this draft from the mail server. Try again in a moment."), { status: 503 }); });
      answer("/api/draft/resume", () => { throw Object.assign(new Error("That draft has reached the server. Open it from Drafts."), { status: 409 }); });
      expect(await m.reply(LUNCH)).toBeNull();
      expect(await m.reply(LUNCH)).toBeNull();
      expect(m.view.get()).toBeNull();
      const words = ["A draft reply to this message is waiting in Drafts. Couldn’t load this draft from the mail server. Try again in a moment.", "A draft reply to this message is waiting in Drafts. Open it from there."];
      expect(toasts).toEqual(words);
      expect(said).toEqual(words);
    });

    it("waits for the reply just closed to be saved before asking what answers the message", async () => {
      const gate = deferred<Json>();
      const asked: string[] = [];
      const { m, env, answer, posted } = setup({ get: async (p: string) => { asked.push(p); return p.startsWith("/api/message/body") ? { ...mail, reply_draft: { draft_id: 7, in_drafts: null, more: 0 } } : { ok: true }; } });
      m.open({ mode: "reply", origKey: 5, to: ["bea@example.test"], subject: "Re: Lunch" });
      m.edit("body", "Thursday suits me.");
      vi.mocked(env.post).mockImplementationOnce(() => gate.promise);
      m.close();
      answer("/api/draft/resume", () => ({ ...reopened, draft_id: 7 }));
      const opening = m.reply(LUNCH);
      await flush();
      expect(asked.filter((p) => p.startsWith("/api/message/body"))).toEqual([]);
      gate.resolve({ ok: true, draft_id: 7, version: 1 });
      const c = (await opening)!;
      expect(c.draftId).toBe(7);
      expect(posted("/api/draft/resume")).toEqual([{ draft_id: 7 }]);
    });

    it("leaves it be for a quick reply's line, which starts one of its own", async () => {
      const { m, posted } = setup({ get: saved({ draft_id: 4, in_drafts: null, more: 0 }), ai: () => false });
      await m.quickReply(LUNCH, "thanks");
      expect(posted("/api/draft/resume")).toEqual([]);
      expect(m.view.get()!.draftId).toBeNull();
    });

    it("opens it in place of the reply AI wrote ahead, whose words never replace yours", async () => {
      const asked: string[] = [];
      const { m, answer } = setup({ get: async (p: string) => { asked.push(p); return p.startsWith("/api/message/body") ? { ...mail, reply_draft: { draft_id: 4, in_drafts: null, more: 0 } } : { status: "ready", body: "AI words." }; } });
      answer("/api/draft/resume", () => reopened);
      await m.openDraftAhead(LUNCH, () => {});
      expect(m.view.get()!.body).toBe("Thursday suits me.");
      expect(asked.some((p) => p.startsWith("/api/ai/draft-ahead"))).toBe(false);
    });
  });

  it("refuses to reopen a draft while one is open, and says so", async () => {
    const { m, toasts, posted } = setup();
    m.open();
    await m.editDraft({ key: 3, folder: "Drafts", uid: 1 });
    expect(toasts).toEqual(["Close the message you’re writing first"]);
    expect(posted("/api/draft/resume")).toEqual([]);
  });

  it("reopens a draft the list can't show by its id, knowing its version", async () => {
    const { m, answer, posted } = setup();
    answer("/api/draft/resume", () => ({ ok: true, draft_id: 4, version: 6, account: FROM, mode: "new", subject: "x", text: "Mine." }));
    await m.editDraft(null, 4);
    expect(posted("/api/draft/resume")).toEqual([{ draft_id: 4 }]);
    m.edit("body", "Mine, more.");
    await m.save();
    expect(posted("/api/draft")[0].base_version).toBe(6);
  });

  it("reopens a draft with its text and files, and saves nothing until an edit", async () => {
    const { m, answer, posted } = setup();
    answer("/api/draft/resume", () => ({ ok: true, draft_id: 4, account: FROM, mode: "reply", subject: "Re: x", to: ["bea@example.test"], cc: [], bcc: ["cy@example.test"], text: "mine", tail_text: "\n\nquoted", in_reply_to: "<a@b>", references: "<a@b>", original_key: 2, participants: [], files: [{ filename: "f", content_type: "x", size: 1, b64: "" }], notes: { plain: true } }));
    await m.editDraft({ key: 3, folder: "Drafts/Old & new", uid: 12 });
    expect(posted("/api/draft/resume")).toEqual([{ key: 3, folder: "Drafts/Old & new", uid: 12 }]);
    const c = m.view.get()!;
    expect(c.origKey).toBe(2);
    expect(c.body).toBe("mine");
    expect(c.dirty).toBe(false);
    expect(c.draftId).toBe(4);
    expect(c.showCc).toBe(true);
    expect(c.attachments.length).toBe(1);
    expect(c.quote!.text).toBe("quoted");
    expect(c.note).toMatch(/plain text/);
  });

  it("drops a row whose draft has gone", async () => {
    const gone = vi.fn();
    const { m, answer } = setup({ draftGone: gone });
    answer("/api/draft/resume", () => { throw Object.assign(new Error("gone"), { status: 409 }); });
    await m.editDraft({ key: 3, folder: "Drafts", uid: 1 });
    expect(gone).toHaveBeenCalledWith({ key: 3, folder: "Drafts", uid: 1 });
    expect(m.view.get()).toBeNull();
  });
});

describe("the AI's words", () => {
  const seed = { mode: "reply" as const, origKey: 4, to: ["bea@example.test"], subject: "Re: x" };

  it("keeps the signature below a draft, and what you wrote one Undo away", async () => {
    const { m, answer } = setup({ signature: () => "Ada" });
    answer("/api/ai/draft-reply", () => ({ ok: true, body: "Sure." }));
    m.open(seed);
    m.edit("body", "mine\n\n-- \nAda");
    await m.aiDraft();
    const c = m.view.get()!;
    expect(c.body).toBe("Sure.\n\n-- \nAda");
    expect(c.rwUndo!.value).toBe("mine\n\n-- \nAda");
    m.rewriteUndo();
    expect(m.view.get()!.body).toBe("mine\n\n-- \nAda");
  });

  it("leaves a composer alone that closed while drafting", async () => {
    const gate = deferred<Json>();
    const { m, env } = setup();
    vi.mocked(env.post).mockImplementationOnce(() => gate.promise);
    const first = m.open(seed)!;
    const asked = m.aiDraft();
    m.close(true);
    const second = m.open(seed)!;
    gate.resolve({ ok: true, body: "late" });
    await asked;
    expect(second.body).toBe("");
    expect(first.body).toBe("");
  });

  it("rewrites the selection only", async () => {
    const { m, answer } = setup({ selection: () => [0, 5] });
    answer("/api/ai/rewrite", (b) => ({ ok: true, text: b.text.toUpperCase() }));
    m.open(seed);
    m.edit("body", "hello world");
    await m.aiRewrite("formal");
    expect(m.view.get()!.body).toBe("HELLO world");
  });

  it("a quick reply starts as its line, and the AI's only replaces an untouched one", async () => {
    const { m, env } = setup({ get: async () => ({ ok: true, account: FROM, from_addr: "bea@example.test", subject: "x", text: "" }) });
    const gate = deferred<Json>();
    vi.mocked(env.post).mockImplementation(async (path: string) => (path === "/api/ai/draft-reply" ? gate.promise : { ok: true, items: {} }));
    await m.quickReply({ key: 4, folder: "INBOX", uid: 1 }, "yes");
    expect(m.view.get()!.body).toBe("Yes, that works for me.");
    expect(m.view.get()!.dirty).toBe(false);
    m.edit("body", "Yes, but later.");
    gate.resolve({ ok: true, body: "AI words" });
    await flush();
    expect(m.view.get()!.body).toBe("Yes, but later.");
  });

  it("a quick reply with AI off is its line alone, and asks AI for nothing", async () => {
    const { m, posted } = setup({ ai: () => false, get: async () => ({ ok: true, account: FROM, from_addr: "bea@example.test", subject: "x", text: "" }) });
    await m.quickReply({ key: 4, folder: "INBOX", uid: 1 }, "yes");
    await flush();
    expect(m.view.get()!.body).toBe("Yes, that works for me.");
    expect(posted("/api/ai/draft-reply")).toEqual([]);
  });

  it("offers a draft only on a reply that still has the original to read", () => {
    const { m } = setup();
    expect(m.aiOffered({ mode: "reply", origKey: 3, resume: null, quote: null })).toBe(true);
    expect(m.aiOffered({ mode: "new", origKey: null, resume: null, quote: null })).toBe(false);
    expect(m.aiOffered({ mode: "reply", origKey: 3, resume: { tail_text: "" }, quote: null })).toBe(false);
  });

  it("a stale draft ahead is never put in the box", async () => {
    const forget = vi.fn();
    const asked: string[] = [];
    const { m, toasts, answer } = setup({ get: async (p: string) => { asked.push(p); return p.includes("draft-ahead") ? { ok: true, status: "none" } : { ok: true, account: FROM, from_addr: "bea@example.test", subject: "x" }; } });
    answer("/api/ai/draft-reply", () => ({ ok: true, body: "fresh" }));
    await m.openDraftAhead({ key: 4, folder: "INBOX", uid: 6 }, forget);
    await flush();
    expect(asked.filter((p) => p !== "/api/snippets")).toEqual(["/api/message/body?key=4&folder=INBOX&uid=6", "/api/ai/draft-ahead?key=4&folder=INBOX&uid=6&peek=1"]);
    expect(forget).toHaveBeenCalled();
    expect(toasts[0]).toMatch(/moved on/);
    expect(m.view.get()!.body).toBe("fresh");
  });

  it("a stale draft ahead with AI off leaves a plain reply, and asks AI for nothing", async () => {
    const forget = vi.fn();
    const { m, toasts, posted } = setup({ ai: () => false, get: async (p: string) => (p.includes("draft-ahead") ? { ok: true, status: "none" } : { ok: true, account: FROM, from_addr: "bea@example.test", subject: "x", text: "" }) });
    await m.openDraftAhead({ key: 4, folder: "INBOX", uid: 6 }, forget);
    await flush();
    expect(forget).toHaveBeenCalled();
    expect(toasts).toEqual([]);
    expect(posted("/api/ai/draft-reply")).toEqual([]);
    expect(m.view.get()!.mode).toBe("reply");
  });
});

describe("write and preview", () => {
  it("asks the server what the text comes to, and shows that instead of the box", async () => {
    const { m, posted, answer } = setup();
    m.open();
    m.edit("body", "**hi**");
    answer("/api/compose/preview", () => ({ ok: true, html: "<p><strong>hi</strong></p>", formatted: true }));
    void m.preview();
    expect(m.view.get()!.previewing).toBe(true);
    expect(m.view.get()!.preview).toBeNull();
    await flush();
    expect(posted("/api/compose/preview")).toEqual([{ text: "**hi**", pictures: [] }]);
    expect(m.view.get()!.preview).toEqual({ html: "<p><strong>hi</strong></p>", formatted: true });
  });

  it("says when a preview can't be had, and goes back to the box", async () => {
    const { m, env, toasts } = setup();
    m.open();
    vi.mocked(env.post).mockRejectedValueOnce(new Error("offline"));
    await m.preview();
    expect(m.view.get()!.previewing).toBe(false);
    expect(toasts.at(-1)).toMatch(/preview/);
  });

  it("Write goes back to the text, with the cursor in it", async () => {
    const { m, focused } = setup();
    m.open();
    m.edit("body", "x");
    await m.preview();
    m.write();
    expect(m.view.get()!.previewing).toBe(false);
    expect(focused.at(-1)).toBe("body");
  });

  it("drops an answer that came after Write", async () => {
    const gate = deferred<Json>();
    const { m, env } = setup();
    m.open();
    vi.mocked(env.post).mockImplementationOnce(() => gate.promise);
    void m.preview();
    m.write();
    gate.resolve({ ok: true, html: "<p>late</p>", formatted: true });
    await flush();
    expect(m.view.get()!.preview).toBeNull();
    expect(m.view.get()!.previewing).toBe(false);
  });

  it("anything that changes the text goes back to it", async () => {
    const { m, answer } = setup({ signature: (e) => (e === "bea@example.test" ? "Bea" : "") });
    m.open({ mode: "reply", origKey: 3, to: ["bea@example.test"] });
    answer("/api/ai/draft-reply", () => ({ ok: true, body: "AI words" }));
    await m.preview();
    await m.aiDraft();
    expect(m.view.get()!.previewing).toBe(false);
    await m.preview();
    m.rewriteUndo();
    m.setFrom("bea@example.test");
    expect(m.view.get()!.previewing).toBe(false);
  });

  it("sends what was typed from a preview", async () => {
    const { m, posted } = setup();
    m.open({ to: ["bea@example.test"], subject: "s" });
    m.edit("body", "**hi**");
    await m.preview();
    m.send();
    await flush();
    expect(posted("/api/send")[0].text).toBe("**hi**");
  });

  it("a closed composer forgets what it was showing", async () => {
    const gate = deferred<Json>();
    const { m, env } = setup();
    m.open();
    vi.mocked(env.post).mockImplementationOnce(() => gate.promise);
    void m.preview();
    m.close(true);
    gate.resolve({ ok: true, html: "x", formatted: true });
    await flush();
    expect(m.view.get()).toBeNull();
  });
});

describe("a picture in the text", () => {
  const png = (name = "chart.png") => new File(["x"], name, { type: "image/png" });

  it("goes where the cursor is, as a mark naming a file that carries its token", async () => {
    const selected: number[][] = [];
    const { m, posted } = setup({ selection: () => [5, 5], select: (a, b) => void selected.push([a, b]) });
    m.open({ to: ["bea@example.test"], subject: "s" });
    m.edit("body", "Hello there");
    m.addFiles([png()], true);
    const c = m.view.get()!;
    const cid = /\(cid:([A-Za-z0-9]+)\)/.exec(c.body)![1]!;
    expect(c.body).toBe(`Hello![chart.png](cid:${cid}) there`);
    expect(selected.at(-1)).toEqual([5 + `![chart.png](cid:${cid})`.length, 5 + `![chart.png](cid:${cid})`.length]);
    await flush();
    expect(m.view.get()!.attachments).toEqual([{ filename: "chart.png", content_type: "image/png", size: 1, b64: "AAAA", cid }]);
    m.send();
    await flush();
    expect(posted("/api/send")[0].attachments).toEqual([{ filename: "chart.png", content_type: "image/png", b64: "AAAA", cid }]);
  });

  it("marks each of several pictures in turn", async () => {
    const { m } = setup();
    m.open();
    m.addFiles([png("a.png"), png("b.png")], true);
    const c = m.view.get()!;
    expect(c.body).toMatch(/^!\[a\.png\]\(cid:\w+\)!\[b\.png\]\(cid:\w+\)$/);
  });

  it("leaves an attachment that isn't a picture as an attachment", async () => {
    const { m } = setup();
    m.open();
    m.addFiles([new File(["x"], "a.pdf", { type: "application/pdf" })], true);
    await flush();
    const c = m.view.get()!;
    expect(c.body).toBe("");
    expect(c.attachments[0]!.cid).toBeUndefined();
  });

  it("leaves a file attached the ordinary way out of the text", async () => {
    const { m } = setup();
    m.open();
    m.addFiles([png()]);
    await flush();
    expect(m.view.get()!.body).toBe("");
    expect(m.view.get()!.attachments[0]!.cid).toBeUndefined();
  });

  it("takes the mark away when the file can't be read", async () => {
    const { m, toasts } = setup({ readFile: async () => { throw new Error("no"); } });
    m.open();
    m.addFiles([png()], true);
    await flush();
    expect(m.view.get()!.body).toBe("");
    expect(toasts.at(-1)).toMatch(/Couldn.t add chart\.png/);
  });

  it("takes the mark away with the file", async () => {
    const { m } = setup();
    m.open();
    m.edit("body", "before  after");
    m.addFiles([png()], true);
    await flush();
    m.edit("body", `before ${m.view.get()!.body.replace("before  after", "").trim()} after`);
    m.removeAttachment(0);
    expect(m.view.get()!.body).toBe("before  after");
  });

  it("goes back to writing when one is added during a preview", async () => {
    const { m } = setup();
    m.open();
    await m.preview();
    m.addFiles([png()], true);
    expect(m.view.get()!.previewing).toBe(false);
  });

  it("tells the preview of its pictures and shows each as the data it holds", async () => {
    const { m, posted, answer } = setup();
    m.open();
    m.addFiles([png()], true);
    await flush();
    const cid = m.view.get()!.attachments[0]!.cid!;
    answer("/api/compose/preview", () => ({ ok: true, html: `<p><img src="cid:${cid}@mailmind" alt="a"/></p>`, formatted: true }));
    await m.preview();
    expect(posted("/api/compose/preview")[0].pictures).toEqual([{ cid, content_type: "image/png" }]);
    expect(m.view.get()!.preview!.html).toBe('<p><img src="data:image/png;base64,AAAA" alt="a"/></p>');
  });

  it("names a picture of a reopened draft again when it goes out", async () => {
    const { m, posted } = setup();
    m.open({ draftId: 3, body: "![a](cid:tok)", to: ["bea@example.test"], subject: "s", attachments: [{ filename: "a.png", content_type: "image/png", size: 1, b64: "AAAA", cid: "tok" }] });
    m.send();
    await flush();
    expect(posted("/api/send")[0].attachments[0].cid).toBe("tok");
  });
});

describe("snippets", () => {
  const SIG = { trigger: "sig", text: "Thanks,\nAda" };
  const NOTE = { trigger: "note", text: "Hi {{name}}, see {{what}} by {{when}}." };

  // A composer with these snippets and a cursor the test moves, as the text box would have it.
  async function writing(list: { trigger: string; text: string }[] = [SIG, NOTE], over: Partial<Env> = {}) {
    const caret = { at: 0, end: 0 }, selected: number[][] = [];
    const t = setup({
      get: vi.fn(async (path: string) => (path === "/api/snippets" ? { ok: true, snippets: list } : { ok: true })),
      selection: () => [caret.at, caret.end],
      select: (a, b) => { caret.at = a; caret.end = b; selected.push([a, b]); },
      ...over,
    });
    t.m.open();
    await flush();
    const type = (body: string, at = body.length, end = at) => { caret.at = at; caret.end = end; t.m.edit("body", body); };
    return { ...t, caret, selected, type, body: () => t.m.view.get()!.body, c: () => t.m.view.get()! };
  }

  it("reads them as a composer opens, and goes on without them if it can't", async () => {
    const { m, env } = await writing();
    expect(env.get).toHaveBeenCalledWith("/api/snippets");
    expect(m.snippets.get()).toEqual([SIG, NOTE]);
    const off = setup({ get: vi.fn(async () => { throw new Error("no"); }) });
    expect(off.m.open()).not.toBeNull();
    await flush();
    expect(off.m.snippets.get()).toEqual([]);
    expect(off.toasts).toEqual([]);
  });

  it("brings in what the word before the cursor names, and leaves the cursor after it", async () => {
    const { m, type, body, caret, c, focused } = await writing();
    type("Bye ;sig there", 8);
    expect(m.tabInBody(false)).toBe(true);
    expect(body()).toBe("Bye Thanks,\nAda there");
    expect([caret.at, caret.end]).toEqual([15, 15]);
    expect(c().dirty).toBe(true);
    expect(focused.at(-1)).toBe("body");
  });

  it("goes back to writing if it was showing a preview", async () => {
    const { m, c } = await writing();
    await m.preview();
    m.insertSnippet(SIG);
    expect(c().previewing).toBe(false);
  });

  it("takes back the check that was waiting, since the message has changed", async () => {
    const { m, c } = await writing();
    m.commitChip("to", "bea@example.test");
    m.send();
    expect(c().guard).not.toBeNull();
    m.insertSnippet(SIG);
    expect(c().guard).toBeNull();
  });

  it("holds to a list when the answer has none", async () => {
    const { m, type, env } = await writing();
    vi.mocked(env.get).mockResolvedValue({ ok: true });
    m.close();
    m.open();
    await flush();
    expect(m.snippets.get()).toEqual([SIG, NOTE]);
    type(";sig");
    expect(m.view.get()!.offer).toEqual(SIG);
  });

  it("takes a name in any case, and the start of one only if nothing else starts so", async () => {
    const { m, type, body } = await writing([SIG, { trigger: "sign", text: "Sign here" }, NOTE]);
    type(";SIG");
    expect(m.tabInBody(false)).toBe(true);                       // the very name, though another starts with it
    expect(body()).toBe(SIG.text);
    type(";si");
    expect(m.tabInBody(false)).toBe(false);                      // two start so
    expect(body()).toBe(";si");
    type(";no");
    expect(m.tabInBody(false)).toBe(true);
    expect(body()).toBe(NOTE.text);
  });

  it.each([
    ["no semicolon", "sig", 3, 3],
    ["the middle of a word", "a;sig", 5, 5],
    ["a name it doesn't know", ";other", 6, 6],
    ["a bare semicolon", ";", 1, 1],
    ["some text selected", ";sig b", 4, 6],
    ["the cursor before it", ";sig", 0, 0],
  ])("leaves Tab as Tab at %s", async (_what, text, at, end) => {
    const { m, type, body } = await writing();
    type(text, at, end);
    expect(m.tabInBody(false)).toBe(false);
    expect(body()).toBe(text);
  });

  it("doesn't bring one in going backwards", async () => {
    const { m, type, body } = await writing();
    type(";sig");
    expect(m.tabInBody(true)).toBe(false);
    expect(body()).toBe(";sig");
  });

  it("selects the first placeholder, and Tab and Shift Tab go through the rest and out at either end", async () => {
    const { m, type, body, selected, c } = await writing();
    type(";note");
    expect(m.tabInBody(false)).toBe(true);
    const text = body(), span = (p: string) => [text.indexOf(p), text.indexOf(p) + p.length];
    expect(selected.at(-1)).toEqual(span("{{name}}"));
    expect(m.tabInBody(false)).toBe(true);
    expect(selected.at(-1)).toEqual(span("{{what}}"));
    expect(m.tabInBody(false)).toBe(true);
    expect(selected.at(-1)).toEqual(span("{{when}}"));
    expect(m.tabInBody(true)).toBe(true);
    expect(selected.at(-1)).toEqual(span("{{what}}"));
    expect(m.tabInBody(true)).toBe(true);
    expect(selected.at(-1)).toEqual(span("{{name}}"));
    expect(m.tabInBody(true)).toBe(false);                       // out through the top, still going through them
    expect(c().filling).toBe(false);
  });

  it("finds the next one after what was typed over this one, and is done past the last", async () => {
    const { m, type, body, selected, c } = await writing([{ trigger: "n", text: "{{a}} and {{b}}" }]);
    type(";n");
    m.tabInBody(false);
    type("Lin and {{b}}", 3);
    expect(m.tabInBody(false)).toBe(true);
    expect(selected.at(-1)).toEqual([8, 13]);
    type("Lin and Bea");
    expect(m.tabInBody(false)).toBe(false);
    expect(c().filling).toBe(false);
    expect(body()).toBe("Lin and Bea");
  });

  it("goes through only what a snippet brought in the way of placeholders", async () => {
    const { m, type, selected } = await writing();
    type("a {{literal}} b", 0);
    expect(m.tabInBody(false)).toBe(false);
    expect(selected).toEqual([]);
    type(";sig {{after}}", 4);
    m.tabInBody(false);
    expect(m.view.get()!.filling).toBe(false);                   // this one's text holds none
    expect(m.tabInBody(false)).toBe(false);
  });

  it("selects none outside what it brought in", async () => {
    const { m, type, caret } = await writing();
    type(";sig {{later}}", 4);
    m.tabInBody(false);
    expect([caret.at, caret.end]).toEqual([SIG.text.length, SIG.text.length]);
  });

  it("offers what Tab would bring in, for as long as the cursor is there", async () => {
    const { m, type, c, caret } = await writing();
    expect(c().offer).toBeNull();
    type(";si");
    expect(c().offer).toEqual(SIG);
    caret.at = caret.end = 1;
    m.caretMoved();
    expect(c().offer).toBeNull();
    caret.at = caret.end = 3;
    m.caretMoved();
    expect(c().offer).toEqual(SIG);
    m.tabInBody(false);
    expect(c().offer).toBeNull();
  });

  it("offers nothing over a selection", async () => {
    const { type, c } = await writing();
    type(";sig b", 4, 6);
    expect(c().offer).toBeNull();
  });

  it("counts as an edit, so it gets saved", async () => {
    const { m, c } = await writing();
    expect(c().dirty).toBe(false);
    m.insertSnippet(SIG);
    expect(c().dirty).toBe(true);
    expect(c().edits).toBe(1);
  });

  it("publishes only when the offer changes", async () => {
    const { m, type } = await writing();
    type("plain");
    const before = m.view.get();
    m.caretMoved();
    expect(m.view.get()).toBe(before);
  });

  it("puts one picked from the list in place of what's selected", async () => {
    const { m, type, body, focused } = await writing();
    type("a XX b", 2, 4);
    m.insertSnippet(SIG);
    expect(body()).toBe(`a ${SIG.text} b`);
    expect(focused.at(-1)).toBe("body");
  });

  it("offers what's selected as a new snippet's text", async () => {
    const { m, type } = await writing();
    type("a XX b", 2, 4);
    expect(m.selectedText()).toBe("XX");
    m.close();
    expect(m.selectedText()).toBe("");
  });

  it("saves and deletes, and shows the list the server answers", async () => {
    const { m, posted, answer } = await writing();
    answer("/api/snippets", () => ({ ok: true, snippets: [SIG] }));
    await expect(m.changeSnippets({ verb: "save", trigger: "sig", text: "x" })).resolves.toBe(true);
    expect(posted("/api/snippets")).toEqual([{ verb: "save", trigger: "sig", text: "x" }]);
    expect(m.snippets.get()).toEqual([SIG]);
  });

  it("says why it couldn't, and keeps the list it had", async () => {
    const { m, answer, toasts } = await writing();
    answer("/api/snippets", () => { throw new Error("a snippet needs some text"); });
    await expect(m.changeSnippets({ verb: "save", trigger: "s", text: "" })).resolves.toBe(false);
    expect(toasts.at(-1)).toBe("Couldn’t save that snippet: a snippet needs some text");
    expect(m.snippets.get()).toEqual([SIG, NOTE]);
  });

  it("keeps the list a change answered with over a read asked before it that answers after it", async () => {
    const read = deferred<Json>();
    const { m, answer } = setup({ get: vi.fn(async (path: string) => (path === "/api/snippets" ? read.promise : { ok: true })) });
    m.open();
    answer("/api/snippets", () => ({ ok: true, snippets: [SIG] }));
    await m.changeSnippets({ verb: "save", trigger: "sig", text: "Thanks,\nAda" });
    read.resolve({ ok: true, snippets: [] });     // what was kept before the save
    await flush();
    expect(m.snippets.get()).toEqual([SIG]);
  });

  it("takes the list a read answers when the change asked after it was refused", async () => {
    const read = deferred<Json>();
    const { m, answer } = setup({ get: vi.fn(async (path: string) => (path === "/api/snippets" ? read.promise : { ok: true })) });
    m.open();
    answer("/api/snippets", () => { throw new Error("a trigger is up to 32 letters, digits, - or _"); });
    await m.changeSnippets({ verb: "save", trigger: "two words", text: "x" });
    read.resolve({ ok: true, snippets: [SIG, NOTE] });
    await flush();
    expect(m.snippets.get()).toEqual([SIG, NOTE]);
  });
});

