// A conversation's messages as the reader shows them, and what stays of them as it is read again.
import type { GetAnswers } from "../../lib/api/types";
import { eachCopyOnce } from "../../lib/copy";

export type ThreadMessage = Extract<GetAnswers["/api/thread"], { ok: true }>["items"][number];

// A message of a conversation by a name it keeps wherever it is filed: its key, and which of the copies that share it, where
// two do. `gone`: the server has it no more, and it is shown as it was last read.
export interface Member { name: string; m: ThreadMessage; gone?: boolean }

export function membersOf(items: ThreadMessage[]): Member[] {
  const shared = new Map<number, number>();
  return eachCopyOnce(items).map((m) => {
    const nth = shared.get(m.key) ?? 0;
    shared.set(m.key, nth + 1);
    return { name: `${m.key}:${nth}`, m };
  });
}

// The conversation read again: what the server has of it `now`, with each message of `was` that `stays` though the server has
// it no more (filed or deleted on another device), where it stood. With none left there, all of it stays as it was read.
export function readOn(was: Member[], now: Member[], stays: (x: Member) => boolean): Member[] {
  if (!now.length) return was.map((x) => ({ ...x, gone: true }));
  const here = new Set(now.map((x) => x.name));
  const out = [...now];
  was.forEach((x, i) => {
    if (here.has(x.name) || !stays(x)) return;
    let at = 0;      // after the nearest message before it that is still shown, or first
    for (let j = i - 1; j >= 0; j--) {
      const before = out.findIndex((o) => o.name === was[j]!.name);
      if (before >= 0) {
        at = before + 1;
        break;
      }
    }
    out.splice(at, 0, { ...x, gone: true });
  });
  return out;
}
