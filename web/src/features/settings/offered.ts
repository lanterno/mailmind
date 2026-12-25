// What Settings offers in the shell the page runs in, as GET /api/shell says, and where it says a secret is kept: the
// account types and credential styles a person may choose among, and the words for where a password or a key goes. The
// sets are the server's: the page keeps only the words it shows each in. Before the shell has come, nothing is offered.
import type { Shell } from "../../lib/api/shell";
import { inWebmail } from "../../lib/api/shell";
import type { AccountType, CredentialStyle } from "../../lib/api/types";

// The types the connection form fills in, by the words it shows them in. GentleMail is the Mac app's own form's, and the
// install's mailbox (`install`) is the webmail's, which no one adds.
const TYPE_WORDS: Partial<Record<AccountType, string>> = { gmail: "Gmail", imap: "Other IMAP", proton: "Proton" };

// The credential styles a person chooses among, by their words: the Bridge's password goes with a Proton account, not
// chosen, and a sign-in, with the account's provider (`signed_in`) or a webmail person's (`session`), is no choice at all.
export type Chosen = Exclude<CredentialStyle, "proton_bridge" | "signed_in" | "session">;
const STYLE_WORDS: Record<Chosen, string> = { keychain: "Password", op: "1Password", env: "Env var" };
const chosen = (style: CredentialStyle): style is Chosen => Object.hasOwn(STYLE_WORDS, style);

// The account types a person may choose among: those the shell lists that the form fills in, Proton only where the
// Bridge's password may be kept.
export function typesOffered(shell: Shell | undefined): [AccountType, string][] {
  return (shell?.account_types ?? []).flatMap((type): [AccountType, string][] => {
    const words = TYPE_WORDS[type];
    if (!words || (type === "proton" && !shell?.can.proton_bridge)) return [];
    return [[type, words]];
  });
}

// The credential styles a person may choose among, in the shell's order.
export function stylesOffered(shell: Shell | undefined): [Chosen, string][] {
  return (shell?.credential_styles ?? []).filter(chosen).map((style) => [style, STYLE_WORDS[style]]);
}

// Where a secret a person gives is kept, as a sentence goes on: the login Keychain of the machine the server runs on, or
// on the server, sealed under the install's key.
export const keptIn = (shell: Shell | undefined) =>
  shell?.secrets_kept === "sealed" ? "on the server, sealed under the install’s key" : "in your login Keychain";

// The same, short, for a row that says a secret is kept.
export const keptShort = (shell: Shell | undefined) => (shell?.secrets_kept === "sealed" ? "sealed on the server" : "in the Keychain");

// While a connection is tested: the Keychain may ask for Touch ID before it lets the password go.
export const testing = (shell: Shell | undefined) =>
  shell?.secrets_kept === "sealed" ? "Testing…" : "Testing… (approve Touch ID if asked)";

// Where a person's mail and settings are, for the words that say so.
export const here = (shell: Shell | undefined) => (inWebmail(shell) ? "on the server" : "on this Mac");

// What the Settings header says of where the connections and preferences are kept.
export const settingsKept = (shell: Shell | undefined) =>
  inWebmail(shell)
    ? "Kept for you on this webmail’s server"
    : "Stored locally in mailmind.config.json · never leaves this machine";
