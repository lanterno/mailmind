// The list: a real listbox. Focus stays on the box and aria-activedescendant says which row you're on, so j and k move a
// screen reader's place too. A row's own actions are for the mouse: an option can't hold a control, and the keyboard has
// e, d, h, u and s.
import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from "react";
import { minute } from "../../lib/clock";
import { avatarHue, dayGroup, initialsOf } from "../../lib/text";
import { Icon } from "../../lib/ui/Icon";
import { toggleMark, type Filing } from "./actions";
import { warmBody } from "./data";
import { onScreen } from "./onScreen";
import { inDaySections, whoOf, type Row } from "./rows";

// A row's DOM id, from its copy's (`Row.id`): a folder's name can hold a space, which an id can't.
const rowId = (id: string) => `row-${encodeURIComponent(id)}`;

// How long a pointer rests on a row before its body is made ready for the first open.
const HOVER_MS = 150;

// One of a row's own actions, for the pointer: an option can't hold a control, so these are hidden from assistive tech with
// the rest of `.racts`, and the key in the title is the keyboard's way to the same thing.
function Ract({ icon, title, danger, filled, mark, onPress }: { icon: string; title: string; danger?: boolean; filled?: boolean; mark?: string; onPress: (el: Element) => void }) {
  return (
    // eslint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/no-static-element-interactions -- the pointer's shortcut, hidden from assistive tech with its parent: the key in its title is the keyboard's
    <span className={danger ? "ract del" : "ract"} data-racts={mark} title={title} onClick={(e) => { e.stopPropagation(); onPress(e.currentTarget); }}><Icon name={icon} className={filled ? "fill" : undefined} /></span>
  );
}

function RowItem({ row, mine, whole, selected, isMarked, showAccount, onOpen, onFile, onSnooze, onStar, onSeen, onFocusRead }: {
  row: Row;
  mine: ReadonlySet<string>;
  whole: boolean;
  selected: boolean;
  isMarked: boolean;
  showAccount: string | null;
  onOpen: () => void;
  onFile: (kind: Filing) => void;
  onSnooze: (anchor: Element) => void;
  onStar: () => void;
  onSeen: () => void;
  onFocusRead: () => void;
}) {
  const needs = Boolean(row.action);
  const who = whoOf(row, mine);
  const what = whole ? " conversation" : "";
  const className = `row cmsg${row.seen ? "" : " unread"}${needs ? " needs" : ""}${selected ? " sel" : ""}${isMarked ? " marked" : ""}`;
  // A moment's rest on a row, before it can be meant: a pointer crossing the list asks for nothing.
  const resting = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const stopResting = () => clearTimeout(resting.current);
  useEffect(() => () => clearTimeout(resting.current), []);
  return (
    // eslint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/interactive-supports-focus -- focus stays on the listbox, which names this through aria-activedescendant, and the app's keys act on it
    <div id={rowId(row.id)} role="option" aria-selected={selected} aria-checked={isMarked} className={className} data-key={row.key} data-folder={row.folder} data-uid={row.uid} data-tid={row.threadId || undefined} data-at={row.at} onClick={() => { stopResting(); onOpen(); }} onDoubleClick={(e) => { if (!(e.target as Element).closest(".cbx,.racts")) onFocusRead(); }}
      onPointerEnter={(e) => { if (e.pointerType === "mouse" && !selected) resting.current = setTimeout(() => void warmBody(row), HOVER_MS); }}
      onPointerLeave={stopResting}>
      <div className="avwrap"><span className="av" style={{ "--h": avatarHue(who.avatarAddr || who.avatarName) } as React.CSSProperties} aria-hidden="true">{initialsOf(who.avatarName, who.avatarAddr)}</span>
        <span className={isMarked ? "cbx on" : "cbx"} aria-hidden="true" title="Select (x)" onClick={(e) => { e.stopPropagation(); toggleMark(row.id, row); }}>{isMarked ? "✓" : ""}</span>
      </div>
      <div className="cmsg-body">
        <div className="r1">
          <span className="from">{who.name}</span>
          {row.count > 1 && row.threadCount > 1 && <span className="thr-count" title={`${row.threadCount} messages`}>{row.threadCount}</span>}
          {row.flagged && <span className="rflag" style={{ color: "var(--gold)" }}><Icon name="star" className="fill" /></span>}
          {row.hasAttach && <span className="rflag" style={{ color: "var(--mute)" }}><Icon name="clip" /></span>}
          {row.isJunk && <span className="tags"><span className="jb">{(row.bucket || "junk").split("/")[0]}</span></span>}
          {showAccount && <span className="acctchip">{showAccount}</span>}
          <span className="when">{row.when}</span>
        </div>
        <div className="r2sub">{!row.seen && <span className="visually-hidden">Unread. </span>}<span className="sj">{row.subject}</span></div>
        {row.summary
          ? <div className="gist"><span className="visually-hidden">Summary: </span>{row.summary}</div>
          : <div className="pv">{row.snippet}</div>}
        {needs && <div className="r4"><span className="rchip need" title={row.action}><span className="visually-hidden">Next step: </span>{row.action}</span></div>}
      </div>
      <div className="racts" aria-hidden="true">
        <Ract icon="archive" title={`Archive${what} (e)`} onPress={() => onFile("archive")} />
        <Ract icon="trash" title={`Delete${what} (d)`} danger onPress={() => onFile("trash")} />
        <Ract icon="clock" title="Snooze (h)" mark="snooze" onPress={onSnooze} />
        <Ract icon={row.seen ? "mail" : "eye"} title={row.seen ? `Mark${what} unread (u)` : `Mark${what} read`} mark="seen" onPress={onSeen} />
        <Ract icon="star" filled={row.flagged} title={`${row.flagged ? "Unstar" : "Star"}${what} (s)`} mark="star" onPress={onStar} />
      </div>
    </div>
  );
}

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
interface Anchor { id: string; y: number }

const yIn = (el: Element, scroller: HTMLElement) => el.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop;

export function MessageList({ above, rows, held, mine, openId, marks, label, folder, isWhole, accountChip, onOpen, onFile, onSnooze, onStar, onSeen, onFocusRead, empty, footer }: {
  above?: React.ReactNode;
  rows: Row[];
  held: HeldWindow | null;     // a list held as the core's view: `rows` are what it holds, each with its place
  mine: ReadonlySet<string>;   // your addresses: a row of your own mail names whom it went to
  openId: string | null;
  marks: ReadonlySet<string>;
  label: string;
  folder: string;
  isWhole: (r: Row) => boolean;
  accountChip: (r: Row) => string | null;
  onOpen: (r: Row) => void;
  onFile: (r: Row, kind: Filing) => void;
  onSnooze: (r: Row, anchor: Element) => void;
  onStar: (r: Row) => void;
  onSeen: (r: Row) => void;
  onFocusRead: () => void;
  empty: React.ReactNode;
  footer: React.ReactNode;
}) {
  const now = minute.useValue();   // compiled, this list keeps its headings until an input changes: midnight is one
  const sections = inDaySections(rows, folder);
  const scrolled = useRef<string | null>(null);
  useEffect(() => {
    if (openId === null || scrolled.current === openId) return;
    const el = document.getElementById(rowId(openId));
    if (!el) return;      // not among the rows the page holds yet: it scrolls there once they come
    scrolled.current = openId;
    el.scrollIntoView({ block: "nearest" });
  }, [openId, rows]);

  // A held list draws the rows its view holds between two spaces standing in for the rest, and says which it shows as it
  // scrolls, once a frame, so its view sends the rows it lacks and the page lets go of the rest.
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
    const options = [...list.querySelectorAll<HTMLElement>("[role=option][data-at]")].map((el) => {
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
    anchor.current = top ? { id: top.el.id, y: yIn(top.el, scroller) } : null;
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
    const el = was && document.getElementById(was.id);
    if (was && el) {
      const moved = yIn(el, scroller) - was.y;
      if (Math.abs(moved) > 0.5) scroller.scrollTop += moved;
      anchor.current = { id: was.id, y: yIn(el, scroller) };
    }
    soon();
  }, [holding, rows, tall]);

  if (!rows.length) return <div id="rows">{above}{empty}</div>;
  const active = openId !== null && rows.some((r) => r.id === openId) ? rowId(openId) : undefined;
  const items: React.ReactNode[] = [];
  let section = "";
  for (const row of rows) {
    const here = sections && row.ts !== null ? dayGroup(row.ts, new Date(now)) : "";
    if (here && here !== section) items.push(<div key={`g-${here}`} className="rgrp" role="presentation">{here}</div>);
    if (here) section = here;
    items.push(<RowItem key={row.id} row={row} mine={mine} whole={isWhole(row)} selected={row.id === openId} isMarked={marks.has(row.id)} showAccount={accountChip(row)} onOpen={() => onOpen(row)} onFile={(kind) => onFile(row, kind)} onSnooze={(anchor) => onSnooze(row, anchor)} onStar={() => onStar(row)} onSeen={() => onSeen(row)} onFocusRead={onFocusRead} />);
  }
  const before = held ? (rows[0]!.at ?? 0) : 0;
  const after = held ? Math.max(0, held.total - (rows.at(-1)!.at ?? 0) - 1) : 0;
  return (
    <div id="rows">
      {above}
      <div ref={box} className="rows-box" role="listbox" tabIndex={0} aria-label={label} aria-activedescendant={active}>
        {held && <div ref={lead} className="rows-gap" role="presentation" style={{ height: before * tall }} />}
        {items}
        {held && <div className="rows-gap" role="presentation" style={{ height: after * tall }} />}
      </div>
      {footer}
    </div>
  );
}
