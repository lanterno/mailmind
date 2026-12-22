// A summary above the mail: the one ingest already wrote, shown at once with no AI call, or the deeper one you ask for.
import { ApiError, post } from "../../lib/api/client";
import type { PostAnswers } from "../../lib/api/types";
import type { RowName } from "../../lib/contract";
import { createStore } from "../../lib/store";
import { askOverLimit } from "../../lib/overLimit";
import { Icon } from "../../lib/ui/Icon";
import { SetUpAi } from "../../lib/ui/SetUpAi";
import type { Row } from "../mailbox";

type Summary = PostAnswers["/api/ai/summarize"];
type Card = { kind: "loading" } | { kind: "error"; error: string; off?: boolean } | { kind: "done"; d: Summary };

const cards = createStore<{ key: string; card: Card } | null>(null);
const inFlight = new Set<string>();

// What is read: a conversation, whichever of its messages is at hand, else the message.
const readOf = (about: RowName) => about.conversation ?? about.copy;
const keyOf = (about: RowName) => JSON.stringify(readOf(about));

export async function summarize(about: RowName, force = false) {
  const key = keyOf(about);
  if (inFlight.has(key)) return;   // a second i asks nothing more of the AI
  inFlight.add(key);
  const show = (card: Card) => {
    if (inFlight.has(key)) cards.set({ key, card });
  };
  show({ kind: "loading" });
  try {
    const d = await post("/api/ai/summarize", force ? { ...readOf(about), force: true } : readOf(about), { askOverLimit });
    show({ kind: "done", d });
  } catch (e) {
    show({ kind: "error", error: e instanceof ApiError ? e.message : String(e), off: e instanceof ApiError && e.aiOff });
  } finally {
    inFlight.delete(key);
  }
}

export function AiCard({ about, row }: { about: RowName | null; row: Row | undefined }) {
  const state = cards.useValue();
  const shown = about && state?.key === keyOf(about) ? state.card : null;
  const rerun = (force = true) => {
    if (about) void summarize(about, force);
  };
  const heading = <span className="ai-mark"><Icon name="wind" />Summary</span>;
  if (!shown) {
    const sum = (row?.summary ?? "").trim(), action = (row?.action ?? "").trim();
    if (!sum && !action) return null;
    return (
      <div className="ai-card stored" id="aiCard">
        <div className="ai-hd">{heading}</div>
        {sum && <div className="ai-tldr">{sum}</div>}
        {action && <div className="ai-action">→ {action}</div>}
        <div className="ai-foot">Saved summary · <button className="btn-retry" onClick={() => rerun(false)}><Icon name="wind" /> Full summary (i)</button></div>
      </div>
    );
  }
  if (shown.kind === "loading") {
    return (
      <div className="ai-card" id="aiCard">
        <div className="ai-hd">{heading}</div>
        <div className="rd-skel"><div className="skb" /><div className="skb" /><div className="skb short" /></div>
        <div className="rd-skelhint"><span className="spin"><Icon name="wind" /></span> Reading the thread…</div>
      </div>
    );
  }
  if (shown.kind === "error") return <div className="ai-card" id="aiCard"><div className="ai-err">Couldn’t summarize{shown.error ? ` — ${shown.error}` : ""}. {shown.off ? <SetUpAi /> : <button className="btn-retry" onClick={() => rerun(false)}>Retry</button>}</div></div>;
  const { d } = shown;
  return (
    <div className="ai-card" id="aiCard">
      <div className="ai-hd">
        {heading}
        {d.cached && <> <span className="ai-cached">cached</span></>}
        {d.stale && <> <span className="ai-stale">thread grew — <button className="btn-retry" onClick={() => rerun()}>re-run</button></span></>}
      </div>
      <div className="ai-tldr">{d.tldr}</div>
      {d.points?.length > 0 && <ul className="ai-points">{d.points.map((p, i) => <li key={i}>{p}</li>)}</ul>}
      {d.action && <div className="ai-action">→ {d.action}</div>}
      <div className="ai-foot">{d.message_count || 1} msg · {d.model} <button className="btn-retry" onClick={() => rerun()}>↻ re-run</button></div>
    </div>
  );
}
