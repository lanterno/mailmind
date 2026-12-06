import { QueryClientProvider } from "@tanstack/react-query";
import { act, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { shellQuery, type Shell } from "../../lib/api/shell";
import { cleanup, renderHook, settle, testClient, waitFor } from "../../lib/testing/renderHook";
import { AdminButton, AdminHome } from "./Admin";
import { adminQuery, useAdminPeople, type People } from "./model";

const STALWART = "https://mail.example.test/admin";
const webmail: Shell = {
  shell: "webmail",
  signed_in: { email: "ada@example.test" },
  account_types: ["install"],
  credential_styles: ["session"],
  can: { add_accounts: false, proton_bridge: false, local_models: false, own_ai_key: false, choose_ai_provider: false, download_database: false },
  secrets_kept: "sealed",
  stalwart_admin_url: STALWART,
};
const desktop: Shell = { ...webmail, shell: "desktop", signed_in: null, secrets_kept: "keychain", stalwart_admin_url: null };

const GB = 1 << 30;
const people: People = {
  complete: true,
  ai_daily_limit_usd_default: 15,
  ai_key_set: true,
  retention_days: 30,
  people: [
    { email: "ada@example.test", admin: true, disabled: false, opened: true, sync_healthy: true, used_bytes: GB, quota_bytes: 5 * GB,
      ai_spent_today_micros: 420_000, ai_daily_limit_usd: 15 },
    { email: "bob@example.test", admin: false, disabled: false, opened: false, sync_healthy: null, used_bytes: 0, quota_bytes: null,
      ai_spent_today_micros: null, ai_daily_limit_usd: 40 },
  ],
};

// What `part` shows, rendered once as the page's first paint is, with the shell and the admin's listing as given.
function shown(part: ReactNode, shell?: Shell, listed?: People): string {
  const client = testClient();
  if (shell) client.setQueryData(shellQuery.queryKey, shell);
  if (listed) client.setQueryData(adminQuery.queryKey, listed);
  return renderToStaticMarkup(<QueryClientProvider client={client}>{part}</QueryClientProvider>);
}
const rowOf = (html: string, email: string) => new RegExp(`<tr data-email="${email}"[^>]*>(.*?)</tr>`).exec(html)?.[1] ?? "";

describe("who is offered the admin page", () => {
  const fetchMock = vi.fn<typeof fetch>();
  beforeEach(() => {
    fetchMock.mockReset();
    vi.stubGlobal("fetch", fetchMock);
    vi.stubGlobal("document", { querySelector: () => ({ content: "tok" }) });
  });
  afterEach(async () => {
    await cleanup();
    vi.unstubAllGlobals();
  });

  it("is never asked on the desktop", async () => {
    const asked = await renderHook(() => useAdminPeople(desktop), { client: testClient() });
    await settle();
    expect(fetchMock).not.toHaveBeenCalled();
    expect(asked.result).toBeUndefined();
  });

  it("is nothing before the shell has come", async () => {
    await renderHook(() => useAdminPeople(undefined), { client: testClient() });
    await settle();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("is the install's admin, whom the people route answers in the webmail", async () => {
    fetchMock.mockImplementation(async () => new Response(JSON.stringify(people), { status: 200 }));
    const asked = await renderHook(() => useAdminPeople(webmail), { client: testClient() });
    await waitFor(() => expect(asked.result).toEqual(people));
    expect(fetchMock.mock.calls[0]![0]).toBe("/api/admin/people");
  });

  it("is not a person the route answers 403, who is asked once and never again", async () => {
    fetchMock.mockImplementation(async () => new Response(JSON.stringify({ status: 403, detail: "This is for the install's admins." }), { status: 403 }));
    const asked = await renderHook(() => useAdminPeople(webmail), { client: testClient() });
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    await settle();
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(asked.result).toBeUndefined();
  });

  it("keeps the last listing when asking again fails, and drops it only on a 403", async () => {
    fetchMock.mockImplementation(async () => new Response(JSON.stringify(people), { status: 200 }));
    const client = testClient();
    const asked = await renderHook(() => useAdminPeople(webmail), { client });
    await waitFor(() => expect(asked.result).toEqual(people));
    // The directory out of reach for a moment: the dialog and what was typed in it stay.
    fetchMock.mockImplementation(async () => new Response(JSON.stringify({ status: 503, detail: "The directory couldn't be reached." }), { status: 503 }));
    await client.refetchQueries({ queryKey: adminQuery.queryKey });
    await waitFor(() => expect(client.getQueryState(adminQuery.queryKey)?.status).toBe("error"));
    // A few turns, so what the failure would change has rendered.
    for (let turn = 0; turn < 5; turn++) await act(async () => void (await new Promise((done) => setTimeout(done, 0))));
    expect(asked.result).toEqual(people);
    // The role gone: the page is no longer theirs.
    fetchMock.mockImplementation(async () => new Response(JSON.stringify({ status: 403, detail: "This is for the install's admins." }), { status: 403 }));
    await client.refetchQueries({ queryKey: adminQuery.queryKey });
    await waitFor(() => expect(asked.result).toBeUndefined());
  });

  it("shows the way in only in the webmail, once the route has answered", () => {
    expect(shown(<AdminButton />, webmail, people)).toContain('id="adminBtn"');
    expect(shown(<AdminButton />, webmail)).toBe("");
    expect(shown(<AdminButton />, desktop, people)).toBe("");
    expect(shown(<AdminButton />)).toBe("");
  });
});

describe("the admin page", () => {
  const page = (listed: People = people, stalwart: string | null = STALWART) => shown(<AdminHome people={listed} stalwart={stalwart} />);

  it("lists each person with how their mail stands, the room it has left and their AI today", () => {
    const html = page();
    const ada = rowOf(html, "ada@example.test"), bob = rowOf(html, "bob@example.test");
    expect(ada).toContain("Admin");
    expect(ada).toContain(">Open<");
    expect(ada).toContain("4.0 GB left of 5.0 GB");
    expect(ada).toContain("$0.42 of $15");
    expect(bob).not.toContain("adm-tag");
    expect(bob).toContain("Not open now");
    expect(bob).toContain("No limit (0 B used)");
    expect(bob).toContain("Not known while their mail isn’t open");
  });

  it("lets each person's daily AI limit be changed, empty where they have the install's default", () => {
    const html = page();
    const ada = rowOf(html, "ada@example.test"), bob = rowOf(html, "bob@example.test");
    // A text field: a number field says "" for what it can't read ("40e"), which would set the install's default.
    expect(ada).toMatch(/<input id="admLimit-ada@example.test" type="text" inputMode="decimal"[^>]*placeholder="15" value=""/);
    expect(bob).toMatch(/<input id="admLimit-bob@example.test" type="text"[^>]*value="40"/);
    expect(bob).toContain("Daily AI limit for bob@example.test, in dollars");
  });

  it("says when the directory couldn't be listed whole, and not otherwise", () => {
    expect(page()).not.toContain('id="admPartial"');
    expect(page({ ...people, complete: false })).toContain("Stalwart’s directory couldn’t be listed whole just now");
  });

  it("says so when the directory lists nobody", () => {
    expect(page({ ...people, people: [] })).toContain("Stalwart lists nobody yet.");
  });

  it("sends the admin to Stalwart's own admin page to add and remove people, saying it asks for its login and two-factor code", () => {
    const html = page();
    expect(html).toContain(`href="${STALWART}"`);
    expect(html).toMatch(/<a[^>]*id="admStalwartLink"[^>]*target="_blank"[^>]*rel="noopener noreferrer"/);
    expect(html).toContain("asks for Stalwart’s own admin");
    expect(html).toContain("two-factor code");
    expect(page(people, null)).not.toContain('id="admStalwart"');
  });

  it("says whether the install's AI key is kept, never what it is, and offers to take it out only when it is", () => {
    const set = page();
    expect(set).toContain("A key is kept: everyone’s AI uses it.");
    expect(set).toContain('id="admKeyClear"');
    expect(set).toMatch(/<input type="password" id="admKey"[^>]*value=""/);
    const unset = page({ ...people, ai_key_set: false });
    expect(unset).toContain("No key is kept, so AI is off for everyone.");
    expect(unset).not.toContain('id="admKeyClear"');
  });

  it("shows the waiting period, held to the server's fewest and most days", () => {
    expect(page()).toMatch(/<input type="number" id="admRetention"[^>]*min="7" max="3650"[^>]*value="30"/);
    expect(page()).toContain("at least 7 days");
  });
});
