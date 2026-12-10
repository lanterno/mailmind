// A list held as the core's view, as it scrolls: it draws the rows its view holds between two spaces standing in for the
// rest, and says which it shows, once a frame, so its view sends the rows it lacks and the page lets go of the rest.
import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from "react";
import { onScreen } from "./onScreen";

// A list held as the core's view: how many rows it has, and where to say which of them the list shows.
export interface HeldWindow { total: number; show: (first: number, count: number) => void }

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

// A row on screen, and how far down the list's content it stood: the list keeps it there as rows come and go above it.
interface Anchor { el: Element; y: number }

const yIn = (el: Element, scroller: HTMLElement) => el.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop;

// The list `held` scrolling, its `rows` the ones its view holds, each with its place (`at`), drawn inside `box` as elements
// saying their place in `data-at`, after the space `lead` and before the space after them: how tall each space is.
export function useHeldScroll(held: HeldWindow | null, rows: readonly { at?: number }[]) {
  const box = useRef<HTMLDivElement>(null);
  const lead = useRef<HTMLDivElement>(null);
  const [tall, setTall] = useState(ROW_GUESS);
  const anchor = useRef<Anchor | null>(null);
  const frame = useRef(0);
  const measure = useEffectEvent(() => {
    frame.current = 0;
    const list = box.current, scroller = scrollerOf(list);
    // A list hidden (a phone reading, focus reading) shows nothing: every row would measure 0 and seem past the screen.
    if (!held || !list || !scroller || !scroller.clientHeight) return;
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
    anchor.current = top ? { el: top.el, y: yIn(top.el, scroller) } : null;
    if (shown) held.show(shown.first, shown.count);
  });
  const soon = useEffectEvent(() => {
    if (!frame.current) frame.current = requestAnimationFrame(() => measure());
  });
  // The list scrolls once it draws rows: an empty one draws its words alone.
  const holding = held !== null && rows.length > 0;
  useEffect(() => {
    const scroller = scrollerOf(box.current);
    if (!holding || !scroller) return;
    // The list keeps its own place as rows come and go above it (`anchor`): the browser's would move it twice.
    scroller.style.overflowAnchor = "none";
    const onScroll = () => soon();
    scroller.addEventListener("scroll", onScroll, { passive: true });
    const resized = new ResizeObserver(onScroll);
    resized.observe(scroller);
    return () => {
      scroller.removeEventListener("scroll", onScroll);
      resized.disconnect();
      cancelAnimationFrame(frame.current);
      frame.current = 0;
      scroller.style.overflowAnchor = "";
    };
  }, [holding]);
  // Rows that came or went above the one on screen moved it: put it back where it stood, then say what shows now.
  useLayoutEffect(() => {
    const scroller = scrollerOf(box.current), was = anchor.current;
    if (!holding || !scroller) return;
    if (was?.el.isConnected) {
      const moved = yIn(was.el, scroller) - was.y;
      if (Math.abs(moved) > 0.5) scroller.scrollTop += moved;
      anchor.current = { el: was.el, y: yIn(was.el, scroller) };
    }
    soon();
  }, [holding, rows, tall]);
  const before = held && rows.length ? (rows[0]!.at ?? 0) * tall : 0;
  const after = held && rows.length ? Math.max(0, held.total - (rows.at(-1)!.at ?? 0) - 1) * tall : 0;
  return { box, lead, before, after };
}
