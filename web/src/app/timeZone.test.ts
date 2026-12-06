import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Shell } from "../lib/api/shell";
import type { Prefs } from "../lib/prefs";

const client = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }));
vi.mock("../lib/api/client", () => ({ get: client.get, post: client.post, refusalOf: () => null }));

const webmail: Shell = {
  shell: "webmail",
  signed_in: { email: "ada@example.test" },
  account_types: ["install"],
  credential_styles: ["session"],
  can: { add_accounts: false, proton_bridge: false, local_models: false, own_ai_key: false, choose_ai_provider: false, download_database: false },
  secrets_kept: "sealed",
  stalwart_admin_url: null,
};
const desktop: Shell = { ...webmail, shell: "desktop", signed_in: null, secrets_kept: "keychain" };

// A fresh copy of the module each test, so its once-a-page-load starts again.
const load = async () => {
  vi.resetModules();
  return { zone: await import("./timeZone"), prefs: await import("../lib/prefs") };
};
const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  vi.resetAllMocks();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("the zone to send", () => {
  it("is the browser's, in the webmail, where the server keeps another", async () => {
    const { zone } = await load();
    expect(zone.zoneToSend(webmail, "", "Asia/Tokyo")).toBe("Asia/Tokyo");
    expect(zone.zoneToSend(webmail, "Europe/Lisbon", "Asia/Tokyo")).toBe("Asia/Tokyo");
  });

  it("is none where the server keeps the same, on the desktop, before the server has said, or where the browser doesn't say", async () => {
    const { zone } = await load();
    expect(zone.zoneToSend(webmail, "Asia/Tokyo", "Asia/Tokyo")).toBeNull();
    expect(zone.zoneToSend(desktop, "", "Asia/Tokyo")).toBeNull();
    expect(zone.zoneToSend(undefined, "", "Asia/Tokyo")).toBeNull();
    expect(zone.zoneToSend(webmail, undefined, "Asia/Tokyo")).toBeNull();
    expect(zone.zoneToSend(webmail, "Asia/Tokyo", "")).toBeNull();
  });

  it("is the one Intl resolves this browser's to", async () => {
    const { zone } = await load();
    expect(zone.browserZone()).toBe(Intl.DateTimeFormat().resolvedOptions().timeZone);
  });
});

describe("sending it", () => {
  it("posts the browser's zone once a page load, and the server's answer stands", async () => {
    const { zone, prefs } = await load();
    const kept = { ...prefs.prefs.get(), time_zone: "Asia/Tokyo" } as Prefs;
    client.post.mockResolvedValue({ ok: true, preferences: kept });
    zone.sendTimeZone(webmail, "", "Asia/Tokyo");
    zone.sendTimeZone(webmail, "", "Asia/Tokyo");
    expect(client.post.mock.calls).toEqual([["/api/preferences", { time_zone: "Asia/Tokyo" }]]);
    await settled();
    expect(prefs.prefs.get().time_zone).toBe("Asia/Tokyo");
  });

  it("posts nothing where there is nothing to send", async () => {
    const { zone } = await load();
    zone.sendTimeZone(webmail, "Asia/Tokyo", "Asia/Tokyo");
    zone.sendTimeZone(desktop, "", "Asia/Tokyo");
    zone.sendTimeZone(webmail, undefined, "Asia/Tokyo");
    expect(client.post).not.toHaveBeenCalled();
  });

  it("says nothing of a zone the server refuses, and keeps what it held", async () => {
    const { zone, prefs } = await load();
    client.post.mockRejectedValue(new Error("refused"));
    zone.sendTimeZone(webmail, "", "Mars/Olympus_Mons");
    await settled();
    expect(client.post).toHaveBeenCalledTimes(1);
    expect(prefs.prefs.get().time_zone).toBe("");
  });
});
