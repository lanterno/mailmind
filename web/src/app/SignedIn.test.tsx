import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Shell } from "../lib/api/shell";
import { SignedIn } from "./SignedIn";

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

const shown = (shell: Shell | undefined) => renderToStaticMarkup(<SignedIn shell={shell} token="tok-123" />);

describe("who is signed in, and Sign out", () => {
  it("in the webmail, says who is signed in and offers Sign out", () => {
    const html = shown(webmail);
    expect(html).toContain(">ada@example.test</span>");
    expect(html).toContain(">Sign out</button>");
  });

  it("signs out with a form's POST to the server's sign-out, carrying the page's CSRF token", () => {
    const html = shown(webmail);
    const form = /<form[^>]*>/.exec(html)![0];
    expect(form).toContain(' method="post"');
    expect(form).toContain(' action="/auth/logout"');
    expect(html).toContain('<input type="hidden" name="csrf" value="tok-123"/>');
    expect(html).toContain('type="submit"');
  });

  it("offers nothing on the desktop, where no one signs in, nor before the shell has come", () => {
    expect(shown(desktop)).toBe("");
    expect(shown(undefined)).toBe("");
    expect(shown({ ...webmail, signed_in: null })).toBe("");
  });
});
