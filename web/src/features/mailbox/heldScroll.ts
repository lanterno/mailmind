// A list held as the core's view, as it scrolls: it draws the rows its view holds between two spaces standing in for the
// rest, and says which it shows, once a frame, so its view sends the rows it lacks and the page lets go of the rest.
import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from "react";
import { endOf, type Held } from "./listView";
import { onScreen } from "./onScreen";

// A list held as the core's view: how many rows it has, those the page holds, from `first` to before `end`, and where to say
// which of them the list shows.
export interface HeldWindow { total: number; first: number; end: number; show: (first: number, count: number) => void }

export const windowOf = ({ held, show }: { held: Held | null; show: HeldWindow["show"] }): HeldWindow | null =>
  held && { total: held.total, first: held.first, end: endOf(held), show };

// What a row is taken to be tall before any is measured: the rows the page doesn't hold stand in at the measured height.
const ROW_GUESS = 76;

// The element the list scrolls in.
function scrollerOf(el: Element | null): HTMLElement | null {
  for (let at = el?.parentElement; at; at = at.parentElement) {
    const y = getComputedStyle(at).overflowY;
    if (y === "auto" || y === "scroll") return at;
  }
  return null;
}

// Bring a row into sight, clear of the list's head and the marked rows' bar, which stay over the rows as they scroll.
export function intoView(row: Element | null) {
  const scroller = scrollerOf(row);
  if (!row || !scroller) return;
  const over = [...scroller.querySelectorAll<HTMLElement>(":scope > .listhead, :scope > .bulkbar")].map((el) => el.offsetHeight);
  scroller.style.scrollPaddingTop = `${Math.max(0, ...over)}px`;
  row.scrollIntoView({ block: "nearest" });
}

// A row on screen, how far down the list's content it stood, and how far down its rows began, under the marked rows' bar or
// without it: the list keeps the row there as others come and go above it.
interface Anchor { el: Element; y: number; from: number; bar: boolean }

const yIn = (el: Element, scroller: HTMLElement) => el.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop;
const anchored = (el: Element, list: HTMLElement, scroller: HTMLElement, bar: boolean): Anchor => ({ el, y: yIn(el, scroller), from: yIn(list, scroller), bar });

// The list `held` scrolling, its `rows` the ones its view holds, each with its place (`at`), drawn inside `box` as elements
// saying their place in `data-at`, after the space `lead` and before the space after them: how tall each space is. `bar`:
// the bar of marked rows is shown over them.
export function useHeldScroll(held: HeldWindow | null, rows: readonly { at?: number }[], bar: boolean) {
  const box = useRef<HTMLDivElement>(null);
  const lead = useRef<HTMLDivElement>(null);
  const [tall, setTall] = useState(ROW_GUESS);
  const anchor = useRef<Anchor | null>(null);
  const frame = useRef(0);
  // Whatever moved the rows since the list last looked (others come or gone above, its width, a word over them, the list
  // shown again), the row on screen goes back where it stood. At its very top the list shows what comes there, new mail or a
  // word of it, and only the marked rows' bar, which a click on a row brings, moves nothing. What it scrolls in, and none
  // while it is hidden (a phone reading, focus reading): every row would measure 0, and seem past the screen.
  const hold = useEffectEvent(() => {
    const list = box.current, scroller = scrollerOf(list), was = anchor.current;
    if (!held || !list || !scroller?.clientHeight) return null;
    if (was) {
      const stays = was.el.isConnected;
      const moved = stays && scroller.scrollTop > 0 ? yIn(was.el, scroller) - was.y : bar === was.bar ? 0 : yIn(list, scroller) - was.from;
      if (Math.abs(moved) > 0.5) scroller.scrollTop += moved;
      anchor.current = stays ? anchored(was.el, list, scroller, bar) : null;
    }
    return { list, scroller };
  });
  const measure = useEffectEvent(() => {
    frame.current = 0;
    const there = hold();
    if (!held || !there) return;
    const { list, scroller } = there;
    const options = [...list.querySelectorAll<HTMLElement>("[data-at]")].map((el) => {
      const r = el.getBoundingClientRect();
      return { el, at: Number(el.dataset.at), top: r.top, bottom: r.bottom };
    });
    if (options.length) {
      const average = (options.at(-1)!.bottom - options[0]!.top) / options.length;
      if (average > 0 && Math.abs(average - tall) > 1) setTall(average);
    }
    const screen = scroller.getBoundingClientRect();
    const start = lead.current?.getBoundingClientRect().top ?? screen.top;
    const shown = onScreen(options, screen, start, tall, held.total);
    const top = options.find((o) => o.bottom > screen.top);
    anchor.current = top ? anchored(top.el, list, scroller, bar) : null;
    if (shown) held.show(shown.first, shown.count);
  });
  const soon = useEffectEvent(() => {
    if (!frame.current) frame.current = requestAnimationFrame(() => measure());
  });
  // The list scrolls once it draws rows: an empty one draws its words alone.
  const holding = held !== null && rows.length > 0;
  // Another list shown where one was scrolled starts at its top.
  useLayoutEffect(() => {
    const scroller = scrollerOf(box.current);
    if (scroller) scroller.scrollTop = 0;
  }, []);
  useEffect(() => {
    const list = box.current, scroller = scrollerOf(list);
    if (!holding || !list || !scroller) return;
    // The list keeps its own place as rows come and go above it (`anchor`): the browser's would move it twice.
    scroller.style.overflowAnchor = "none";
    const onScroll = () => soon();
    scroller.addEventListener("scroll", onScroll, { passive: true });
    // The list's own size, or what stands over its rows, a word that comes there among them: none of it draws the rows again.
    const onMoved = () => {
      hold();
      soon();
    };
    const resized = new ResizeObserver(onMoved);
    const watch = () => {
      for (const el of [scroller, ...scroller.children]) resized.observe(el);
    };
    // What comes over the rows later may grow later still, as the word of new mail does once the AI has a line on it.
    const joined = new MutationObserver(() => {
      watch();
      onMoved();
    });
    watch();
    joined.observe(scroller, { childList: true });
    return () => {
      scroller.removeEventListener("scroll", onScroll);
      resized.disconnect();
      joined.disconnect();
      cancelAnimationFrame(frame.current);
      frame.current = 0;
      scroller.style.overflowAnchor = "";
    };
  }, [holding]);
  // Whatever it was drawn again for, then it says what shows now.
  useLayoutEffect(() => {
    if (holding && hold()) soon();
  });
  // In place of the rows the page doesn't hold: one it holds and leaves out, on its way off the list, leaves no gap.
  return { box, lead, before: held ? held.first * tall : 0, after: held ? Math.max(0, held.total - held.end) * tall : 0 };
}
