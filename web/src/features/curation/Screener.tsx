// The first-contact gate: senders this inbox hasn't decided on. A sender tray, not a message list. The AI may suggest a verdict,
// on a click, for the senders it is sure of. Only a click on a row decides.
import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { aiOffered, offLine } from "../../lib/ai";
import { ApiError, get, post } from "../../lib/api/client";
import type { AiStatus, Verdict } from "../../lib/api/types";
import { askOverLimit } from "../../lib/overLimit";
import { avatarHue, calling, initialsOf } from "../../lib/text";
import { toast } from "../../lib/toast";
import { Icon } from "../../lib/ui/Icon";
import { Scene } from "../../lib/ui/Scene";
import { go } from "../../app/route";
import { readAgain, useDigest } from "../mailbox";
import { decisionWords } from "./screenerWords";

const VERDICT_WORD: Record<Verdict, string> = { keep: "Let in", block: "Screen out" };

export const useScreener = (account: string | undefined) =>
  useQuery({ queryKey: ["screener", account], queryFn: () => get(`/api/screener?account=${encodeURIComponent(account!)}`), enabled: Boolean(account) });

// Asked for on a click and kept for the session, so coming back to the Screener spends nothing.
function useSuggestions(account: string | undefined, said: AiStatus | null | undefined) {
  const { data, isFetching, refetch } = useQuery({
    queryKey: ["screenerSuggestions", account],
    queryFn: () => post("/api/screener/suggest", { account: account! }, { askOverLimit }),
    enabled: false,
    staleTime: Infinity,
    gcTime: Infinity,
    retry: false,
  });
  const ask = async () => {
    const { data: answer, error } = await refetch();
    if (error) toast(error instanceof ApiError && error.aiOff ? `${offLine(said)}. Set it up in Settings, under AI.` : error instanceof ApiError && error.overLimit ? "Today’s AI limit is reached" : "Couldn’t get suggestions");
    else if (answer && !answer.suggestions.length) toast("The AI isn’t sure of any of these");
  };
  return { asked: data !== undefined, asking: isFetching, ask, by: new Map((data?.suggestions ?? []).map((s) => [s.from_addr, s])) };
}

export function ScreenerPane({ account }: { account: string | undefined }) {
  const qc = useQueryClient();
  const { data } = useScreener(account);
  const said = useDigest().data?.ai;
  const suggested = useSuggestions(account, said);
  const ai = aiOffered(said);     // AI turned off: no verdict is suggested, and nothing offers one
  const [decided, setDecided] = useState<ReadonlySet<string>>(new Set());
  const rows = (data?.items ?? []).filter((s) => !decided.has(s.from_addr));
  const decide = async (addr: string, name: string | null | undefined, verdict: Verdict) => {
    setDecided(new Set([...decided, addr]));
    try {
      await post("/api/rules", { token: addr, verdict });
      toast(decisionWords(verdict, name, addr));
      readAgain(qc);
      void qc.invalidateQueries({ queryKey: ["screener"] });
    } catch {
      toast("Couldn’t apply");
      setDecided(new Set([...decided].filter((a) => a !== addr)));
    }
  };
  const theirs = (addr: string) => go({ source: { kind: "search", q: `from:${addr}`, account: account ?? "" }, opened: null });
  if (!data) return <div id="rows"><div className="nores" role="status">Loading…</div></div>;
  if (!rows.length) {
    return <div id="rows"><div className="nores allclear"><div className="ac-h">Screener clear</div><div className="ac-b">Every sender in this inbox has been let in or screened out.</div></div></div>;
  }
  return (
    <div id="rows" className="gate">
      <div className="gate-hero"><Scene p="gt" seed={9} par="xMaxYMid slice" /><h2>At the gate</h2></div>
      <div className="gate-card">
        <p>Someone new waits here until you let them in, and their mail comes to your Inbox from then on, or screen them out.</p>
        {ai && (
          <div className="scr-bar">
            <span>{suggested.asked ? `The AI suggests a verdict for ${suggested.by.size} of these. You still decide.` : "The AI can suggest a verdict for the senders it’s sure of. You still decide."}</span>
            <button className="scr-suggest" disabled={suggested.asking} onClick={() => void suggested.ask()}><Icon name="wind" /> {suggested.asking ? "Reading…" : suggested.asked ? "Suggest again" : "Suggest"}</button>
          </div>
        )}
      </div>
      {rows.map((s) => {
        const hint = ai ? suggested.by.get(s.from_addr) : undefined;
        return (
          <div className={hint ? `scr-row suggested ${hint.verdict}` : "scr-row"} key={s.from_addr} data-scr={s.from_addr}>
            <span className="av" style={{ "--h": avatarHue(s.from_addr) } as React.CSSProperties} aria-hidden="true">{initialsOf(s.from_name, s.from_addr)}</span>
            <div className="scr-who">
              <div className="scr-nm">{s.from_name || s.from_addr}</div>
              <div className="scr-ad">{s.from_addr} · {s.count} message{s.count === 1 ? "" : "s"} · {s.when}</div>
              {hint && <div className="scr-hint"><Icon name="wind" /> <b>{VERDICT_WORD[hint.verdict]}?</b> {hint.why}</div>}
            </div>
            <div className="scr-acts">
              <button className="scr-see" title={`Read what ${calling(s.from_name, s.from_addr) ?? s.from_addr} sent`} onClick={() => theirs(s.from_addr)}>Their mail</button>
              <button className={hint?.verdict === "keep" ? "scr-allow suggested" : "scr-allow"} onClick={() => void decide(s.from_addr, s.from_name, "keep")}><Icon name="check" /> Let in</button>
              <button className={hint?.verdict === "block" ? "scr-block suggested" : "scr-block"} onClick={() => void decide(s.from_addr, s.from_name, "block")}><Icon name="ban" /> Screen out</button>
            </div>
          </div>
        );
      })}
    </div>
  );
}
