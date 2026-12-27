// Where the composer shows. A reply to the message the reader shows is written under it, in the place the reader keeps for one; anything
// else, a reply on a phone, and one popped out are in a window over the page.
import { useEffect, useRef } from "react";
import { createStore } from "../../lib/store";
import { composing } from "./compose";
import { isReply } from "./model";

// The reader's place: under which messages (a conversation's, as mail that comes in it changes which one a reply answers), and where.
interface Place { keys: number[]; el: HTMLElement }
export const replyPlace = createStore<Place | null>(null);

// Settled as a composer opens, and kept while it is open but for Pop out: it never moves of itself under what is being typed. `caret`:
// where the cursor was in the text as it popped out, which the window's box starts at.
export const composerAt = createStore<{ id: number; here: boolean; caret?: [number, number] } | null>(null);

composing.view.subscribe(() => {
  const c = composing.view.get();
  if (!c) return composerAt.set(null);
  if (composerAt.get()?.id === c.id) return;
  const wide = !matchMedia("(max-width:820px)").matches;
  composerAt.set({ id: c.id, here: isReply(c) && wide && c.origKey !== null && Boolean(replyPlace.get()?.keys.includes(c.origKey)) });
});

// The reply as it stands, in a window, the cursor where it was.
export function popOut() {
  const at = composerAt.get(), box = document.querySelector<HTMLTextAreaElement>("#cmpBody");
  if (at?.here) composerAt.set({ id: at.id, here: false, caret: [box?.selectionStart ?? 0, box?.selectionEnd ?? 0] });
}

// Whether the keys pressed at `target` are the composer's: any, while it is a window; else those in it.
export const composerHasKeys = (target: Element | null) => composing.isOpen() && (!composerAt.get()?.here || Boolean(target?.closest?.("#composeModal")));

// The reader's place for a reply to one of `keys`. Once it is gone for good, as another message is opened, a reply left open in it closes,
// which saves what was written.
export function useReplyPlace(keys: number[]) {
  const el = useRef<HTMLDivElement>(null);
  const said = keys.join(" ");
  useEffect(() => {
    if (!el.current || !said) return;
    const place = { keys: said.split(" ").map(Number), el: el.current };
    replyPlace.set(place);
    return () => {
      if (replyPlace.get() === place) replyPlace.set(null);
      setTimeout(() => {
        const key = composing.view.get()?.origKey;
        if (composerAt.get()?.here && !(key != null && replyPlace.get()?.keys.includes(key))) composing.close();
      });
    };
  }, [said]);
  return el;
}
