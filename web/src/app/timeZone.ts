// The browser's time zone, kept as the person's own in the webmail, so their App on the server reads the clock where they are:
// a snooze to "tomorrow" wakes at eight in their morning, not the server's. It goes once a page load, once the server has said
// what it keeps, and only where that differs. On the desktop the server is on this machine, in its zone, and nothing is sent.
import { useEffect } from "react";
import { post } from "../lib/api/client";
import { inWebmail, useShell, type Shell } from "../lib/api/shell";
import { prefs, prefsRead } from "../lib/prefs";

// The zone this browser is in, by its IANA name (`Europe/Lisbon`): "" where it doesn't say.
export function browserZone(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "";
  } catch {
    return "";
  }
}

// The zone to send: the browser's, in the webmail, where the server keeps another. `kept` is undefined until the server has said.
export function zoneToSend(shell: Shell | undefined, kept: string | undefined, zone: string): string | null {
  if (!inWebmail(shell) || kept === undefined || !zone || zone === kept) return null;
  return zone;
}

let sent = false;

// Send it, at most once a page load. A zone the server doesn't know is refused, and its own zone stands: nothing is said.
export function sendTimeZone(shell: Shell | undefined, kept: string | undefined, zone = browserZone()) {
  const to = sent ? null : zoneToSend(shell, kept, zone);
  if (to === null) return;
  sent = true;
  post("/api/preferences", { time_zone: to }).then((answer) => prefs.set(answer.preferences), () => {});
}

// As the page opens: once the shell and the preferences have come.
export function useTimeZone() {
  const shell = useShell();
  const read = prefsRead.useValue();
  useEffect(() => {
    if (read) sendTimeZone(shell, prefs.get().time_zone);
  }, [shell, read]);
}
