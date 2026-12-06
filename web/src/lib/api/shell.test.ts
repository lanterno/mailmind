import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, renderHook, testClient, waitFor } from "../testing/renderHook";
import { inWebmail, useShell, type Shell } from "./shell";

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

describe("the shell", () => {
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

  it("is read from the server once, however many ask", async () => {
    fetchMock.mockImplementation(async () => new Response(JSON.stringify(webmail), { status: 200 }));
    const client = testClient();
    const first = await renderHook(() => useShell(), { client });
    const second = await renderHook(() => useShell(), { client });
    await waitFor(() => expect(first.result).toEqual(webmail));
    await waitFor(() => expect(second.result).toEqual(webmail));
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0]![0]).toBe("/api/shell");
  });

  it("is nothing while it comes, or when it couldn't be read", async () => {
    fetchMock.mockImplementation(async () => new Response("{}", { status: 500 }));
    const shown = await renderHook(() => useShell(), { client: testClient() });
    expect(shown.result).toBeUndefined();
    await waitFor(() => expect(fetchMock).toHaveBeenCalled());
    expect(shown.result).toBeUndefined();
  });

  it("says whether the page runs in the webmail", () => {
    expect(inWebmail(webmail)).toBe(true);
    expect(inWebmail(desktop)).toBe(false);
    expect(inWebmail(undefined)).toBe(false);
  });
});
