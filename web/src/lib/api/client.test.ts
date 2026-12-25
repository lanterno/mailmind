import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AI_OVER_HEADER, ApiError, refusalOf, saidOf, request } from "./client";

const answer = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
const problem = (status: number, body: object) =>
  new Response(JSON.stringify({ status, ...body }), { status, headers: { "Content-Type": "application/problem+json" } });

describe("request", () => {
  const fetchMock = vi.fn<typeof fetch>();
  beforeEach(() => {
    fetchMock.mockReset();
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("document", { querySelector: () => ({ content: "tok" }) });
  });
  afterEach(() => vi.unstubAllGlobals());
  const sent = (call: number) => new Headers(fetchMock.mock.calls[call]![1]!.headers);

  it("sends the token on every request and gives back the JSON", async () => {
    fetchMock.mockResolvedValue(answer(200, { ok: true }));
    await expect(request("/api/stats")).resolves.toEqual({ ok: true });
    expect(sent(0).get("X-CSRF-Token")).toBe("tok");
  });

  it("raises the server's error with what kind it is", async () => {
    fetchMock.mockResolvedValue(problem(409, { type: "/problems/ai-off", title: "AI is off", detail: "AI is off", ai_off: true }));
    const e = await request("/api/x").catch((x: unknown) => x);
    expect(e).toBeInstanceOf(ApiError);
    expect(e).toMatchObject({ message: "AI is off", status: 409, type: "/problems/ai-off", aiOff: true, overLimit: false });
  });

  it("takes no words from an answer that isn't a problem document", async () => {
    fetchMock.mockResolvedValue(answer(409, { ok: false, error: "the old shape" }));
    await expect(request("/api/x")).rejects.toMatchObject({ message: "HTTP 409", detail: "", type: "about:blank" });
  });

  it("reads a problem document: its detail as the message, its type, and what the page acts on", async () => {
    fetchMock.mockResolvedValue(problem(409, { type: "/problems/conflict", title: "Conflict", detail: "This draft changed.", conflict: true, version: 4 }));
    const e = await request("/api/x").catch((x: unknown) => x);
    expect(e).toBeInstanceOf(ApiError);
    expect(e).toMatchObject({ message: "This draft changed.", detail: "This draft changed.", status: 409, type: "/problems/conflict", conflict: true, busy: false });
    expect((e as ApiError).problem["version"]).toBe(4);
  });

  it("reads each flag a problem may carry", async () => {
    fetchMock.mockResolvedValue(problem(409, { type: "/problems/busy", busy: true, read_only: true, retry: true, ai_off: true }));
    await expect(request("/api/x")).rejects.toMatchObject({ busy: true, readOnly: true, retry: true, aiOff: true, overLimit: false, detail: "", message: "HTTP 409" });
  });

  it("names the status when the answer isn't JSON, or isn't an object", async () => {
    fetchMock.mockResolvedValue(new Response("nope", { status: 500 }));
    await expect(request("/api/x")).rejects.toMatchObject({ message: "HTTP 500", status: 500, type: "about:blank", detail: "" });
    fetchMock.mockResolvedValue(answer(404, ["not", "one"]));
    await expect(request("/api/x")).rejects.toMatchObject({ message: "HTTP 404", status: 404, problem: {} });
  });

  it("takes a 4xx for the server's no, and anything else for a failure the page words", () => {
    expect(refusalOf(new ApiError(404, { detail: "not found" }))?.detail).toBe("not found");
    expect(refusalOf(new ApiError(409, {}))).not.toBeNull();
    for (const e of [new ApiError(500, { detail: "send failed" }), new ApiError(502, {}), new Error("offline"), null]) expect(refusalOf(e)).toBeNull();
  });

  it("has the server's words for its no and for a mail server it couldn't reach, and none for a fault of its own", () => {
    expect([404, 502, 500].map((status) => saidOf(new ApiError(status, { detail: "said" })))).toEqual(["said", "said", ""]);
    expect(saidOf(new Error("offline"))).toBe("");
  });

  it("at the limit, a request nobody asked about gets the error", async () => {
    fetchMock.mockResolvedValue(problem(402, { type: "/problems/over-limit", detail: "over", over_limit: true }));
    await expect(request("/api/x")).rejects.toMatchObject({ status: 402, overLimit: true });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("at the limit, asks with what a problem document says, and a yes sends it once more", async () => {
    const over = { type: "/problems/over-limit", detail: "today's AI spending has reached the daily limit", over_limit: true, spent_micros: 15, limit_micros: 10 };
    fetchMock.mockResolvedValueOnce(problem(402, over)).mockResolvedValueOnce(answer(200, { ok: true }));
    const ask = vi.fn(async () => true);
    await expect(request("/api/x", { askOverLimit: ask })).resolves.toEqual({ ok: true });
    expect(ask).toHaveBeenCalledWith({ status: 402, ...over });
    expect(sent(1).get(AI_OVER_HEADER)).toBe("allow");
  });

  it("at the limit, a yes sends it once more with the header", async () => {
    fetchMock.mockResolvedValueOnce(answer(402, { over_limit: true, spent_micros: 15 })).mockResolvedValueOnce(answer(200, { ok: 1 }));
    const ask = vi.fn(async () => true);
    await expect(request("/api/x", { askOverLimit: ask })).resolves.toEqual({ ok: 1 });
    expect(ask).toHaveBeenCalledWith({ over_limit: true, spent_micros: 15 });
    expect(sent(1).get(AI_OVER_HEADER)).toBe("allow");
  });

  it("at the limit, a no is the error, and a second 402 doesn't ask again", async () => {
    fetchMock.mockImplementation(async () => answer(402, { over_limit: true }));
    await expect(request("/api/x", { askOverLimit: async () => false })).rejects.toMatchObject({ overLimit: true });
    fetchMock.mockClear();
    const ask = vi.fn(async () => true);
    await expect(request("/api/x", { askOverLimit: ask })).rejects.toMatchObject({ overLimit: true });
    expect(ask).toHaveBeenCalledTimes(1);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});

describe("a session that ended", () => {
  const fetchMock = vi.fn<typeof fetch>();
  const assign = vi.fn();
  let kept: Map<string, string>;
  const signIn = (more: object = {}) =>
    problem(401, { type: "/problems/sign-in", title: "Sign in", detail: "Sign in to read your mail.", login: "/auth/login", ...more });

  // The client as a page loads it: a tab whose storage holds `kept`, at /folder/a%40example.test/INBOX?q=x.
  async function loaded() {
    vi.resetModules();
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("document", { querySelector: () => ({ content: "tok" }) });
    vi.stubGlobal("location", { pathname: "/folder/a%40example.test/INBOX", search: "?q=x", assign });
    vi.stubGlobal("sessionStorage", {
      getItem: (k: string) => kept.get(k) ?? null,
      setItem: (k: string, v: string) => void kept.set(k, v),
      removeItem: (k: string) => void kept.delete(k),
    });
    return import("./client");
  }
  // How a request stands a moment after it is made.
  const settled = async (p: Promise<unknown>) =>
    Promise.race([p.then(() => "resolved", () => "rejected"), new Promise((done) => setTimeout(() => done("pending"), 20))]);

  beforeEach(() => {
    fetchMock.mockReset();
    assign.mockReset();
    kept = new Map();
  });
  afterEach(() => vi.unstubAllGlobals());

  it("sends the browser to sign in, to come back to the path and query it was on", async () => {
    const client = await loaded();
    fetchMock.mockResolvedValue(signIn());
    expect(await settled(client.request("/api/digest"))).toBe("pending");     // nothing on the page says it failed as it goes
    expect(assign).toHaveBeenCalledExactlyOnceWith(`/auth/login?next=${encodeURIComponent("/folder/a%40example.test/INBOX?q=x")}`);
  });

  it("goes once, however many requests come back signed out", async () => {
    const client = await loaded();
    fetchMock.mockImplementation(async () => signIn());
    await Promise.all([settled(client.request("/api/digest")), settled(client.request("/api/folders")), settled(client.get("/api/shell"))]);
    expect(assign).toHaveBeenCalledTimes(1);
  });

  it("a sign-in that comes back to another 401 at once goes no further round: the page gets the error", async () => {
    let client = await loaded();
    fetchMock.mockImplementation(async () => signIn());
    await settled(client.request("/api/digest"));
    client = await loaded();                                                  // back from the provider: a fresh page
    await expect(client.request("/api/digest")).rejects.toMatchObject({ status: 401, type: "/problems/sign-in" });
    expect(assign).toHaveBeenCalledTimes(1);
  });

  it("once signed in again, a session that ends later goes to sign in again", async () => {
    let client = await loaded();
    fetchMock.mockResolvedValueOnce(signIn());
    await settled(client.request("/api/digest"));
    client = await loaded();
    fetchMock.mockResolvedValueOnce(answer(200, { ok: true }));
    await expect(client.request("/api/digest")).resolves.toEqual({ ok: true });
    fetchMock.mockResolvedValueOnce(signIn());
    await settled(client.request("/api/digest"));
    expect(assign).toHaveBeenCalledTimes(2);
  });

  it("goes again after a minute: a sign-in that long ago says nothing of this one", async () => {
    kept.set("mm_sign_in_sent", String(Date.now() - 61_000));
    const client = await loaded();
    fetchMock.mockResolvedValue(signIn());
    await settled(client.request("/api/digest"));
    expect(assign).toHaveBeenCalledTimes(1);
  });

  it("takes any other 401, or a 403, for an error like any other", async () => {
    const client = await loaded();
    fetchMock.mockResolvedValueOnce(problem(401, { type: "about:blank" })).mockResolvedValueOnce(problem(403, { type: "/problems/sign-in" }));
    await expect(client.request("/api/x")).rejects.toMatchObject({ status: 401 });
    await expect(client.request("/api/x")).rejects.toMatchObject({ status: 403 });
    expect(assign).not.toHaveBeenCalled();
  });

  it("signs in on this server, whatever another the problem names", async () => {
    const client = await loaded();
    fetchMock.mockResolvedValue(signIn({ login: "//elsewhere.example.test/x" }));
    await settled(client.request("/api/x"));
    expect(assign.mock.calls[0]![0]).toMatch(/^\/auth\/login\?next=/);
  });

  it("with storage that refuses, still goes only once from a page", async () => {
    const client = await loaded();
    vi.stubGlobal("sessionStorage", { getItem: () => { throw new Error("denied"); }, setItem: () => { throw new Error("denied"); }, removeItem: () => {} });
    fetchMock.mockImplementation(async () => signIn());
    await settled(client.request("/api/x"));
    await settled(client.request("/api/y"));
    expect(assign).toHaveBeenCalledTimes(1);
  });
});
