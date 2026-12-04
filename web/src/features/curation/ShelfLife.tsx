// A sender's or a domain's shelf life: how long its mail stays in the Inbox before it goes to Trash. The list sits with the learned
// rules. The dialog shows what the next round would take before anything is kept, and the server says what is no shelf life, in
// words the dialog shows.
import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Dialog, Modal, ModalOverlay } from "react-aria-components";
import { get, post, refusalOf } from "../../lib/api/client";
import type { GetAnswers } from "../../lib/api/types";
import { useLayer } from "../../lib/backTrap";
import { entries } from "../../lib/entries";
import { shortAddress } from "../../lib/text";
import { toast } from "../../lib/toast";
import { useDigest } from "../mailbox";
import { shelfForm, type ShelfForm } from "./open";
import { goingWords, hoursOf, inUnits, lifeWords, moreWords, unreadWords, type Unit } from "./shelfWords";

type Preview = GetAnswers["/api/rules/expiry"];
// What the form counts in, in the menu's order and words.
const UNITS = entries<Unit, string>({ hours: "hours", days: "days" });

// What the next round would take, as the server read it off the Inbox just now.
function Going({ shown }: { shown: Preview }) {
  const { data: digest } = useDigest();
  const nameOf = (a: string) => digest?.aliases?.[a] || shortAddress(a);
  const more = moreWords(shown.count, shown.examples.length);
  const unread = unreadWords(shown.results.filter((r) => r.error).map((r) => nameOf(r.account)));
  return (
    <div className="sweep-going" id="shelfGoing" role="status">
      <div>{goingWords(shown.count)}</div>
      {shown.examples.map((m, i) => (
        <div className="sg-subj" key={i}>{m.subject || "(no subject)"} · {new Date(m.arrived).toLocaleDateString([], { month: "short", day: "numeric" })}</div>
      ))}
      {more && <div className="sg-undo">{more}</div>}
      {unread && <div className="sg-note">{unread}</div>}
    </div>
  );
}

function Fields({ form }: { form: ShelfForm }) {
  const qc = useQueryClient();
  const held = form.hours !== null;                    // one this sender has: the dialog changes it, and names no other sender
  const [token, setToken] = useState(form.token);
  const [life, setLife] = useState(form.hours === null ? { amount: "", unit: "days" as Unit } : inUnits(form.hours));
  const [shown, setShown] = useState<Preview | null>(null);
  const [why, setWhy] = useState("");
  const [busy, setBusy] = useState(false);
  // What was shown is of the sender and the hours it was asked about: a change to either asks again before anything is kept.
  const typed = (change: () => void) => {
    change();
    setShown(null);
    setWhy("");
  };
  const look = async () => {
    const hours = hoursOf(life.amount, life.unit);
    if (hours === null) return setWhy("Say how long as a whole number of hours or days.");
    setBusy(true);
    setWhy("");
    try {
      setShown(await get(`/api/rules/expiry?token=${encodeURIComponent(token.trim())}&hours=${hours}`));
    } catch (e) {
      setWhy(refusalOf(e)?.detail || "Couldn’t look at your Inbox. Try again in a moment.");
    }
    setBusy(false);
  };
  const keep = async (said: Preview) => {
    setBusy(true);
    setWhy("");
    try {
      await post("/api/rules", { token: said.token, verdict: "expire", hours: said.hours });
      void qc.invalidateQueries({ queryKey: ["rules"] });
      toast(`Mail from ${said.token} leaves your Inbox after ${lifeWords(said.hours)}`);
      shelfForm.set(null);
    } catch (e) {
      setWhy(refusalOf(e)?.detail || "Couldn’t save the shelf life.");
      setBusy(false);
    }
  };
  return (
    <form className="do-plan" onSubmit={(e) => { e.preventDefault(); void (shown ? keep(shown) : look()); }}>
      <div className="do-hd">{held ? "Change shelf life" : "New shelf life"}</div>
      <label className="flt-lbl" htmlFor="shelfToken">Mail from this sender or domain</label>
      <input className="flt-in" id="shelfToken" spellCheck={false} placeholder="name@host or domain.com" value={token} readOnly={held} disabled={busy} onChange={(e) => typed(() => setToken(e.target.value))} />
      <label className="flt-lbl" htmlFor="shelfAmount">leaves your Inbox for Trash once it has been there</label>
      <div className="shelf-life">
        <input className="flt-in" id="shelfAmount" inputMode="decimal" autoComplete="off" value={life.amount} disabled={busy} onChange={(e) => typed(() => setLife({ ...life, amount: e.target.value }))} />
        <select className="flt-in" id="shelfUnit" aria-label="Hours or days" value={life.unit} disabled={busy} onChange={(e) => typed(() => setLife({ ...life, unit: e.target.value as Unit }))}>
          {UNITS.map(([unit, words]) => <option key={unit} value={unit}>{words}</option>)}
        </select>
      </div>
      <div className="flt-note">It goes whether or not you have read it or starred it. MailMind checks about once an hour. Undo doesn’t bring it back: it stays in Trash until your mail server empties that.</div>
      {busy && !shown && <div className="flt-note" role="status">Looking at your Inbox…</div>}
      {shown && <Going shown={shown} />}
      {why && <div className="do-err" id="shelfWhy" role="alert">{why}</div>}
      <div className="do-foot">
        <button type="submit" className="btn-retry strong" id="shelfSave" disabled={busy}>{shown ? (held ? "Save" : "Set shelf life") : "See what goes"}</button>
        <button type="button" className="do-cancel" onClick={() => shelfForm.set(null)}>Cancel</button>
      </div>
    </form>
  );
}

export function ShelfLifeDialog() {
  const form = shelfForm.useValue();
  useLayer(form !== null, () => shelfForm.set(null));
  return (
    <ModalOverlay className="do-overlay show" isOpen={form !== null} isDismissable onOpenChange={(open) => { if (!open) shelfForm.set(null); }}>
      <Modal className="modal-through">
        <Dialog aria-label={form?.hours == null ? "New shelf life" : "Change shelf life"} className="do-panel">
          {form && <Fields form={form} />}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

export function ShelfLives() {
  const qc = useQueryClient();
  const { data } = useQuery({ queryKey: ["rules"], queryFn: () => get("/api/rules") });
  const lives = Object.entries(data?.rules?.expire_hours ?? {}).sort(([a], [b]) => a.localeCompare(b));
  // No hours is no shelf life: the rule goes, and the mail stays where it is.
  const clear = async (token: string) => {
    try {
      await post("/api/rules", { token, verdict: "expire", hours: 0 });
      toast(`Cleared the shelf life for ${token}`);
      void qc.invalidateQueries({ queryKey: ["rules"] });
    } catch (e) {
      toast(refusalOf(e)?.detail || "Couldn’t clear the shelf life");
    }
  };
  return (
    <>
      <div className="lbl">Shelf life</div>
      <div id="shelfList">
        {lives.length
          ? lives.map(([token, hours]) => (
            <div className="flt" key={token} data-token={token}>
              <div className="flt-q"><code>{token}</code><span>Leaves your Inbox after {lifeWords(hours)}</span></div>
              <button aria-label={`Change the shelf life for ${token}`} onClick={() => shelfForm.set({ token, hours })}>Change</button>
              <button aria-label={`Clear the shelf life for ${token}`} onClick={() => void clear(token)}>Clear</button>
            </div>
          ))
          : <span style={{ color: "var(--faint)", fontSize: 10 }}>none</span>}
      </div>
      <button className="ctx-save" id="newShelfLife" onClick={() => shelfForm.set({ token: "", hours: null })}>+ New shelf life</button>
    </>
  );
}
