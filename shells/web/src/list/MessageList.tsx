// The message list, virtualized: one fixed row height, a node only for the rows on screen, and only the rows the
// core says to hold kept in memory. Rows the core has not sent yet show as placeholders.
import { useCallback, useEffect, useLayoutEffect, useReducer, useRef, useState } from "react";
import type { MailList } from "#contract/MailList";
import type { MessageRow } from "#contract/MessageRow";
import type { RowsShown } from "#contract/RowsShown";
import type { CoreClient } from "../core/client";
import { HeldList } from "../core/held-list";

const ROW_HEIGHT = 64;
// Rows drawn past each edge of the screen, so a fast scroll shows rows rather than gaps.
const OVERSCAN = 6;

export function MessageList({ client, list }: { client: CoreClient; list: MailList }) {
  const [held, setHeld] = useState<HeldList>();
  const [failure, setFailure] = useState<string>();
  const [, rowsArrived] = useReducer((n: number) => n + 1, 0);
  const [visible, setVisible] = useState<RowsShown>({ first: 0, count: 0 });
  const scroller = useRef<HTMLDivElement>(null);
  const frame = useRef(0);

  useEffect(() => {
    const opened = new HeldList(client, list, rowsArrived, setFailure);
    setHeld(opened);
    return () => opened.close();
  }, [client, list]);

  const measure = useCallback(() => {
    frame.current = 0;
    const element = scroller.current;
    if (!element) return;
    const first = Math.floor(element.scrollTop / ROW_HEIGHT);
    const count = Math.ceil(element.clientHeight / ROW_HEIGHT) + 1;
    setVisible((was) => (was.first === first && was.count === count ? was : { first, count }));
  }, []);

  // Scroll events come faster than frames: the window is read once a frame, and sent only when it changed.
  const onScroll = useCallback(() => {
    if (!frame.current) frame.current = requestAnimationFrame(measure);
  }, [measure]);

  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element) return;
    measure();
    const resized = new ResizeObserver(measure);
    resized.observe(element);
    return () => {
      resized.disconnect();
      cancelAnimationFrame(frame.current);
    };
  }, [measure]);

  useEffect(() => {
    if (visible.count > 0) held?.show(visible);
  }, [held, visible]);

  const firstShown = held?.row(visible.first) !== undefined;
  useFirstRowsMark(firstShown);

  const total = held?.total ?? 0;
  const start = Math.max(0, visible.first - OVERSCAN);
  const end = Math.min(total, visible.first + visible.count + OVERSCAN);
  const drawn = [];
  for (let i = start; i < end; i++) {
    drawn.push(<Row key={i} index={i} total={total} row={held?.row(i)} />);
  }

  return (
    <div className="list" ref={scroller} onScroll={onScroll} role="list" aria-label="Inbox" aria-busy={!firstShown}>
      {failure && <p className="failure">{failure}</p>}
      <div className="list-body" style={{ height: total * ROW_HEIGHT }}>
        {drawn}
      </div>
    </div>
  );
}

function Row({ index, total, row }: { index: number; total: number; row: MessageRow | undefined }) {
  const place = { transform: `translateY(${index * ROW_HEIGHT}px)` };
  if (!row) {
    return (
      <div className="row placeholder" style={place} role="listitem" aria-posinset={index + 1} aria-setsize={total}>
        <span className="bar-short" />
        <span className="bar-long" />
      </div>
    );
  }
  return (
    <div className={row.unread ? "row unread" : "row"} style={place} role="listitem" aria-posinset={index + 1} aria-setsize={total}>
      <div className="line">
        <span className="sender">{row.sender}</span>
        {row.flagged && <span className="mark flagged" aria-label="Flagged">⚑</span>}
        {row.attachment && <span className="mark" aria-label="Has an attachment">📎</span>}
        <time className="date" dateTime={new Date(row.date * 1000).toISOString()}>
          {row.date ? DATE.format(row.date * 1000) : ""}
        </time>
      </div>
      <div className="line">
        <span className="subject">{row.subject}</span>
        <span className="snippet">{row.snippet}</span>
      </div>
    </div>
  );
}

const DATE = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" });

// Marks when the first rows are in the page, for `just web measure` and `just desktop measure`:
// "mailmind:rows-committed" and the window's title (which the desktop shell can see) once React has put them in
// the DOM, and "mailmind:first-rows" once a frame showing them has painted. A hidden window paints no frames, so
// only the first two come there.
function useFirstRowsMark(shown: boolean): void {
  const marked = useRef(false);
  useEffect(() => {
    if (!shown || marked.current) return;
    marked.current = true;
    performance.mark("mailmind:rows-committed");
    document.title = "Inbox · MailMind";
    // The frame after this commit has painted once the next task runs.
    requestAnimationFrame(() => setTimeout(() => performance.mark("mailmind:first-rows")));
  }, [shown]);
}
