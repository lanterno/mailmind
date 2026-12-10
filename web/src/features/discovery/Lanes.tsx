// Two saved searches that read better as something other than rows: newsletters as a river, receipts as a ledger.
import { useEffect } from "react";
import { EMPTY } from "../../lib/emptyWords";
import type { Copy } from "../../lib/copy";
import { shortAddress } from "../../lib/text";
import { myAddresses } from "../compose";
import { useHeldScroll, whoOf, type Row, type Mailbox } from "../mailbox";
import { fmtMoney, ledger, monthName } from "./model";

const accountOf = (m: Mailbox, r: Row) => m.aliases[r.account] || shortAddress(r.account);

// A lane is a search held as the core's view: it draws the rows its view holds between two spaces standing in for the
// rest, and says which it shows as it scrolls, as the message list does.
function useHeldLane(m: Mailbox) {
  const held = m.list.held ? { total: m.list.held.total, show: m.list.show } : null;
  return useHeldScroll(held, m.rows);
}

// j and k move here too, so what opens stays in view. `open` is the open copy (`copyId`).
function useOpenInView(open: Copy | null) {
  const key = open?.key ?? null, folder = open?.folder ?? "", uid = open?.uid ?? 0;
  useEffect(() => {
    if (key !== null) document.querySelector(`#rows [data-key="${key}"][data-uid="${uid}"][data-folder="${CSS.escape(folder)}"]`)?.scrollIntoView({ block: "nearest" });
  }, [key, folder, uid]);
}

export function FeedRiver({ m }: { m: Mailbox }) {
  useOpenInView(m.openCopy);
  const { box, lead, before, after } = useHeldLane(m);
  if (!m.rows.length && m.list.isSuccess) return <div id="rows"><div className="nores">{EMPTY.feed}</div></div>;
  const mine = myAddresses(m.digest);
  return (
    <div id="rows">
      <div ref={box} className="feed-river">
        <div ref={lead} role="presentation" style={{ height: before }} />
        {m.rows.map((r) => (
          // eslint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/no-noninteractive-element-interactions -- the pointer's shortcut: the button in its heading is the keyboard's way in
          <article key={r.id} className={`fr-card${r.seen ? "" : " unread"}${r.id === m.openId ? " reading" : ""}`} data-key={r.key} data-folder={r.folder} data-uid={r.uid} data-at={r.at} onClick={() => m.open(r)}>
            <div className="fr-kicker">
              <span className="fr-pub">{whoOf(r, mine).name}</span><span className="fr-dot">·</span><span className="fr-when">{r.when}</span>
              <span className="fr-dot">·</span><span className="fr-acct">{accountOf(m, r)}</span>
            </div>
            <h2 className="fr-head"><button className="fr-open" onClick={(e) => { e.stopPropagation(); m.open(r); }}>{r.subject || "(no subject)"}</button></h2>
            {(r.summary || r.snippet) && <p className="fr-deck">{r.summary || r.snippet}</p>}
            <button className="fr-arch" title="Read &amp; archive" aria-label={`Archive “${r.subject || "(no subject)"}”`} onClick={(e) => { e.stopPropagation(); m.file(r, "archive"); }}>Archive ↓</button>
          </article>
        ))}
        <div role="presentation" style={{ height: after }} />
      </div>
    </div>
  );
}

export function PaperTrail({ m }: { m: Mailbox }) {
  useOpenInView(m.openCopy);
  const { box, lead, before, after } = useHeldLane(m);
  if (!m.rows.length && m.list.isSuccess) return <div id="rows"><div className="nores">{EMPTY.receipts}</div></div>;
  const mine = myAddresses(m.digest);
  return (
    <div id="rows">
      <div ref={box} className="paper-trail">
        <div ref={lead} role="presentation" style={{ height: before }} />
        {ledger(m.rows).map((month) => (
          <section key={month.ym || "undated"} aria-label={monthName(month.ym)}>
            <div className="pt-month">
              <span className="pt-mname">{monthName(month.ym)}</span>
              <span className="pt-mtot">
                {month.lines.length} item{month.lines.length === 1 ? "" : "s"}
                {month.totals.length > 0 && "  —  "}
                {month.totals.map(([cur, val], i) => <span key={cur}>{i > 0 && "  ·  "}<b>{fmtMoney(cur, val)}</b></span>)}
              </span>
            </div>
            {month.lines.map(({ row, amount, refund, shown }) => (
              <button key={row.id} className={`pt-row${row.seen ? "" : " unread"}${row.id === m.openId ? " reading" : ""}`} data-key={row.key} data-folder={row.folder} data-uid={row.uid} data-at={row.at} onClick={() => m.open(row)}>
                <div className="pt-main">
                  <div className="pt-merch">{whoOf(row, mine).name} <span className="fr-acct" style={{ fontSize: 10 }}>· {accountOf(m, row)}</span></div>
                  <div className="pt-desc">{refund ? "↩ " : ""}{row.subject || "(no subject)"}</div>
                </div>
                <div>
                  <div className={`pt-amount${amount ? (refund ? " refund" : "") : " none"}`}>{amount ? fmtMoney(amount.cur, shown!) : "—"}</div>
                  <div className="pt-date">{row.when}</div>
                </div>
              </button>
            ))}
          </section>
        ))}
        <div role="presentation" style={{ height: after }} />
      </div>
    </div>
  );
}
