import { QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Shell } from "../../lib/api/shell";
import { shellQuery } from "../../lib/api/shell";
import { testClient } from "../../lib/testing/renderHook";
import { here, keptIn, keptShort, settingsKept, stylesOffered, testing, typesOffered } from "./offered";
import { ConnectionForm, Connections } from "./Settings";

const webmail: Shell = {
  shell: "webmail",
  signed_in: { email: "ada@example.test" },
  account_types: ["install"],
  credential_styles: ["session"],
  can: { add_accounts: false, proton_bridge: false, local_models: false, own_ai_key: false, choose_ai_provider: false, download_database: false },
  secrets_kept: "sealed",
  stalwart_admin_url: null,
};
const desktop: Shell = {
  shell: "desktop",
  signed_in: null,
  account_types: ["gmail", "imap", "proton", "gentlemail"],
  credential_styles: ["keychain", "op", "env", "proton_bridge"],
  can: { add_accounts: true, proton_bridge: true, local_models: true, own_ai_key: true, choose_ai_provider: true, download_database: true },
  secrets_kept: "keychain",
  stalwart_admin_url: null,
};

type Row = Parameters<typeof ConnectionForm>[0]["row"];
const row = (type: string, credential: object): Row => ({
  email: "ada@example.test", type, alias: "", signature: "", host: type === "imap" ? "imap.example.test" : null, port: 993,
  starttls: false, smtp_host: null, smtp_port: 465, smtp_starttls: false, disabled: false, trash: "Trash", credential, defaults_applied: {},
} as unknown as Row);
const INSTALL = row("install", { set: true, style: "session" });
const GMAIL = row("gmail", { set: true, style: "keychain" });

// What a part of Settings shows with `shell` read from the server, rendered once as the page's first paint is.
function shown(shell: Shell | undefined, part: ReactNode): string {
  const client = testClient();
  if (shell) client.setQueryData(shellQuery.queryKey, shell);
  return renderToStaticMarkup(<QueryClientProvider client={client}>{part}</QueryClientProvider>);
}
const form = (shell: Shell | undefined, r: Row) =>
  shown(shell, <ConnectionForm row={r} signatureDefault="" done={() => {}} cancel={() => {}} shell={shell} />);
const buttons = (html: string, group: string) => {
  const seg = new RegExp(`<div class="seg" role="group" aria-label="${group}">(.*?)</div>`).exec(html);
  return seg ? [...seg[1]!.matchAll(/<button[^>]*>([^<]*)<\/button>/g)].map((m) => m[1]) : [];
};

describe("the account types and credential styles offered", () => {
  it("are the shell's that the form fills in: GentleMail is the Mac app's own form's", () => {
    expect(typesOffered(desktop)).toEqual([["gmail", "Gmail"], ["imap", "Other IMAP"], ["proton", "Proton"]]);
    expect(stylesOffered(desktop)).toEqual([["keychain", "Password"], ["op", "1Password"], ["env", "Env var"]]);
  });
  it("are none in the webmail, whose one mailbox logs in with the person's sign-in", () => {
    expect(typesOffered(webmail)).toEqual([]);
    expect(stylesOffered(webmail)).toEqual([]);
  });
  it("leave Proton out where the Bridge's password can't be kept", () => {
    const noBridge = { ...desktop, can: { ...desktop.can, proton_bridge: false } };
    expect(typesOffered(noBridge).map(([t]) => t)).toEqual(["gmail", "imap"]);
  });
  it("are none before the shell has come", () => {
    expect(typesOffered(undefined)).toEqual([]);
    expect(stylesOffered(undefined)).toEqual([]);
  });
});

describe("where a secret is said to be kept", () => {
  it("is the login Keychain where the shell keeps secrets there", () => {
    expect(keptIn(desktop)).toBe("in your login Keychain");
    expect(keptShort(desktop)).toBe("in the Keychain");
    expect(testing(desktop)).toBe("Testing… (approve Touch ID if asked)");
    expect(here(desktop)).toBe("on this Mac");
    expect(settingsKept(desktop)).toBe("Stored locally in mailmind.config.json · never leaves this machine");
  });
  it("is on the server, sealed, where the shell seals them, and the webmail never names this Mac or the Keychain", () => {
    expect(keptIn(webmail)).toBe("on the server, sealed under the install’s key");
    expect(keptShort(webmail)).toBe("sealed on the server");
    expect(testing(webmail)).toBe("Testing…");
    expect(here(webmail)).toBe("on the server");
    expect(settingsKept(webmail)).toBe("Kept for you on this webmail’s server");
    for (const words of [keptIn(webmail), keptShort(webmail), testing(webmail), here(webmail), settingsKept(webmail)]) {
      expect(words).not.toMatch(/Mac|Keychain|Touch ID|mailmind\.config\.json/);
    }
  });
});

describe("the connection form", () => {
  it("on the desktop, offers the types and credential styles the shell lists, the password kept in the Keychain", () => {
    const html = form(desktop, GMAIL);
    expect(buttons(html, "Type")).toEqual(["Gmail", "Other IMAP", "Proton"]);
    expect(buttons(html, "Credential")).toEqual(["Password", "1Password", "Env var"]);
    expect(html).toContain("Kept in your login Keychain, never in a file.");
  });
  it("offers only the credential styles the shell lists", () => {
    const html = form({ ...desktop, credential_styles: ["keychain", "proton_bridge"] }, GMAIL);
    expect(buttons(html, "Credential")).toEqual(["Password"]);
    expect(html).not.toContain("1Password");
  });
  it("in the webmail, edits the install's mailbox with no type, no password and no word of the Keychain", () => {
    const html = form(webmail, INSTALL);
    expect(buttons(html, "Type")).toEqual([]);
    expect(buttons(html, "Credential")).toEqual([]);
    expect(html).not.toContain(">Password<");
    expect(html).not.toMatch(/Keychain|1Password|Proton/);
    expect(html).toContain('id="setAlias"');
    expect(html).toContain('id="setSig"');
    expect(html).toContain("Save connection");
  });
});

describe("the connections", () => {
  it("may be added to on the desktop", () => {
    expect(shown(desktop, <Connections />)).toContain("+ Add a connection");
  });
  it("can't be added to in the webmail, which reads only the mailbox a person signed in with", () => {
    expect(shown(webmail, <Connections />)).not.toContain("Add a connection");
  });
  it("offer no add before the shell has come", () => {
    expect(shown(undefined, <Connections />)).not.toContain("Add a connection");
  });
});
