// The install's admin page, in the webmail only, and only for a person the install's routes answer as its admin
// (`GET /api/admin/people` answers 200): each person the mail server's directory lists, with the room their mail has
// left and what they may spend on AI in a day, which the admin changes; the install's AI key, which is never shown
// again once kept; and how many days a removed person's mail is kept. People are added and removed in Stalwart's own
// admin page, which asks for Stalwart's login and its two-factor code: the page only links to it.
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Dialog, Modal, ModalOverlay } from "react-aria-components";
import { post, refusalOf } from "../../lib/api/client";
import { LIMITS } from "../../lib/api/limits.gen";
import { useShell } from "../../lib/api/shell";
import { useLayer } from "../../lib/backTrap";
import { askConfirm } from "../../lib/confirm";
import { toast } from "../../lib/toast";
import { Icon } from "../../lib/ui/Icon";
import {
  adminOpen, adminQuery, dollars, fullness, limitFrom, limitShown, mailState, retentionFrom, roomLeft, spentToday, useAdminPeople,
  type People, type Person,
} from "./model";

// What a change that failed says: the server's words for a refusal, the page's for anything else. A number typed out of
// bounds is told in words that name the server's limits, so the forms leave the browser's own checks off (`noValidate`).
const failed = (e: unknown, words: string) => refusalOf(e)?.detail || words;

// The install's admin's way in, beside Sign out: nothing for anyone else.
export function AdminButton() {
  if (!useAdminPeople(useShell())) return null;
  return (
    <button className="tbtn icon" id="adminBtn" title="The install’s people, AI key and waiting period" aria-label="Admin" onClick={() => adminOpen.set(true)}>
      <Icon name="shield" />
    </button>
  );
}

export function Admin() {
  const open = adminOpen.useValue();
  const shell = useShell();
  const people = useAdminPeople(shell);
  const shown = open && people !== undefined;
  useLayer(shown, () => adminOpen.set(false));
  return (
    <ModalOverlay className="settings show" isOpen={shown} isDismissable onOpenChange={adminOpen.set}>
      <Modal className="modal-through">
        <Dialog aria-labelledby="admTitle" className="set-box adm-box">
          {people && <AdminHome people={people} stalwart={shell?.stalwart_admin_url ?? null} />}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

export function AdminHome({ people, stalwart }: { people: People; stalwart: string | null }) {
  return (
    <>
      <div className="set-head">
        <div>
          <h3 id="admTitle">The install’s people</h3>
          <div className="set-sub">What each person may spend on AI, the install’s AI key, and how long a removed person’s mail is kept.</div>
        </div>
        <button className="x" id="admClose" aria-label="Close" onClick={() => adminOpen.set(false)}>✕</button>
      </div>
      <div className="set-body" id="admBody">
        {!people.complete && (
          <div className="set-help adm-partial" id="admPartial" role="status">
            Stalwart’s directory couldn’t be listed whole just now, so someone may be missing below.
          </div>
        )}
        <PeopleTable people={people} />
        <AddRemove stalwart={stalwart} />
        <AiKey set={people.ai_key_set} />
        <Retention days={people.retention_days} />
      </div>
    </>
  );
}

function PeopleTable({ people }: { people: People }) {
  if (!people.people.length) return <div className="nores" id="admNobody" style={{ padding: 30 }}>Stalwart lists nobody yet.</div>;
  return (
    <table className="adm-people" id="admPeople" aria-label="People">
      <thead>
        <tr><th scope="col">Person</th><th scope="col">Mail</th><th scope="col">Room left</th><th scope="col">AI today</th><th scope="col">Daily AI limit</th></tr>
      </thead>
      <tbody>
        {people.people.map((p) => <PersonRow key={p.email} p={p} fallback={people.ai_daily_limit_usd_default} />)}
      </tbody>
    </table>
  );
}

function PersonRow({ p, fallback }: { p: Person; fallback: number }) {
  const full = fullness(p);
  return (
    <tr data-email={p.email} className={p.disabled ? "off" : undefined}>
      <th scope="row" className="adm-who">
        <span className="em">{p.email}</span>
        {p.admin && <span className="adm-tag">Admin</span>}
      </th>
      <td className={p.sync_healthy === false ? "adm-mail bad" : "adm-mail"}>{mailState(p)}</td>
      <td className="adm-room">
        {roomLeft(p)}
        {full !== null && <span className="adm-bar" aria-hidden="true"><span style={{ width: `${Math.round(full * 100)}%` }} /></span>}
      </td>
      <td className="adm-spent">{spentToday(p)}</td>
      <td className="adm-limit"><LimitField p={p} fallback={fallback} /></td>
    </tr>
  );
}

// A person's daily AI limit: dollars, or empty for the install's default. A text field, so what was typed is what
// limitFrom reads: a number field says "" for what it can't read ("40e"), which would read as the install's default.
function LimitField({ p, fallback }: { p: Person; fallback: number }) {
  const qc = useQueryClient();
  const was = limitShown(p, fallback);
  const [typed, setTyped] = useState(was);
  const [said, setSaid] = useState("");
  const [busy, setBusy] = useState(false);
  const save = async () => {
    const read = limitFrom(typed);
    if (!read.ok) {
      setSaid(read.why);
      return;
    }
    setBusy(true);
    try {
      const now = await post("/api/admin/people/limit", { email: p.email, daily_limit_usd: read.value });
      setSaid("");
      setTyped(read.value === null ? "" : String(now.ai_daily_limit_usd));
      toast(`${p.email} may spend ${dollars(now.ai_daily_limit_usd)} on AI a day`);
      void qc.invalidateQueries({ queryKey: adminQuery.queryKey });
    } catch (e) {
      setSaid(failed(e, "The limit couldn’t be set."));
    } finally {
      setBusy(false);
    }
  };
  const id = `admLimit-${p.email}`;
  return (
    <form className="adm-field" noValidate onSubmit={(e) => { e.preventDefault(); void save(); }}>
      <label className="visually-hidden" htmlFor={id}>{`Daily AI limit for ${p.email}, in dollars`}</label>
      <span className="adm-cur" aria-hidden="true">$</span>
      <input
        id={id}
        type="text"
        inputMode="decimal"
        value={typed}
        placeholder={`${fallback}`}
        onChange={(e) => setTyped(e.target.value)}
      />
      <button type="submit" className="set-mini" disabled={busy || typed.trim() === was}>{busy ? "Setting…" : "Set"}</button>
      {said && <div className="err" role="alert">{said}</div>}
    </form>
  );
}

function AddRemove({ stalwart }: { stalwart: string | null }) {
  if (!stalwart) return null;
  return (
    <section className="set-form" id="admStalwart" aria-labelledby="admStalwartTitle">
      <div className="lbl" id="admStalwartTitle">Adding and removing people</div>
      <div className="set-help">
        People are added and removed in Stalwart, the install’s mail server. Its admin page asks for Stalwart’s own admin
        login and its two-factor code. Someone removed there keeps their mail here for the waiting period below.
      </div>
      <a className="set-mini set-link" id="admStalwartLink" href={stalwart} target="_blank" rel="noopener noreferrer">
        Open Stalwart’s admin page <Icon name="external" />
      </a>
    </section>
  );
}

// The install's AI key: kept sealed on the server and never shown again, only whether one is kept.
function AiKey({ set }: { set: boolean }) {
  const qc = useQueryClient();
  const [typed, setTyped] = useState("");
  const [said, setSaid] = useState("");
  const [busy, setBusy] = useState(false);
  const done = (words: string) => {
    setSaid("");
    toast(words);
    void qc.invalidateQueries({ queryKey: adminQuery.queryKey });
  };
  const keep = async () => {
    if (!typed.trim()) return;
    setBusy(true);
    try {
      await post("/api/admin/ai-key", { key: typed });
      setTyped("");
      done("The install’s AI key is kept");
    } catch (e) {
      setSaid(failed(e, "The key couldn’t be kept."));
    } finally {
      setBusy(false);
    }
  };
  const takeOut = async () => {
    const yes = await askConfirm({
      title: "Take out the install’s AI key?",
      body: "Everyone’s AI stops until another key is kept here.",
      yes: "Take it out",
    });
    if (!yes) return;
    setBusy(true);
    try {
      await post("/api/admin/ai-key/clear", {});
      done("The install’s AI key is taken out");
    } catch (e) {
      setSaid(failed(e, "The key couldn’t be taken out."));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="set-form" id="admAiKey" aria-labelledby="admAiKeyTitle">
      <label className="lbl" id="admAiKeyTitle" htmlFor="admKey">The install’s AI key</label>
      <div className="pref-line">
        <span className="set-cred" id="admKeyState">
          <span className="lock"><Icon name="lock" /></span> {set ? "A key is kept: everyone’s AI uses it." : "No key is kept, so AI is off for everyone."}
        </span>
        {set && <button type="button" className="set-mini danger" id="admKeyClear" disabled={busy} onClick={() => void takeOut()}>Take it out</button>}
      </div>
      <form className="ai-row" onSubmit={(e) => { e.preventDefault(); void keep(); }}>
        <input
          type="password"
          id="admKey"
          value={typed}
          autoComplete="off"
          spellCheck={false}
          placeholder={set ? "Paste a new key to replace it" : "Paste the key"}
          onChange={(e) => setTyped(e.target.value)}
        />
        <button type="submit" className="set-mini" disabled={busy || !typed.trim()}>{busy ? "Keeping…" : "Keep key"}</button>
      </form>
      <div className="set-help">Kept sealed on this server, and never shown again, here or anywhere.</div>
      {said && <div className="err" role="alert">{said}</div>}
    </section>
  );
}

// How many days a removed person's mail is kept before it is deleted.
function Retention({ days }: { days: number }) {
  const qc = useQueryClient();
  const [typed, setTyped] = useState(String(days));
  const [said, setSaid] = useState("");
  const [busy, setBusy] = useState(false);
  const save = async () => {
    const read = retentionFrom(typed);
    if (!read.ok) {
      setSaid(read.why);
      return;
    }
    setBusy(true);
    try {
      const now = await post("/api/admin/retention", { days: read.value });
      setSaid("");
      setTyped(String(now.retention_days));
      toast(`A removed person’s mail is kept ${now.retention_days} days`);
      void qc.invalidateQueries({ queryKey: adminQuery.queryKey });
    } catch (e) {
      setSaid(failed(e, "The waiting period couldn’t be set."));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="set-form" id="admRetentionBox" aria-labelledby="admRetentionTitle">
      <label className="lbl" id="admRetentionTitle" htmlFor="admRetention">The waiting period</label>
      <form className="ai-row" noValidate onSubmit={(e) => { e.preventDefault(); void save(); }}>
        <input
          type="number"
          id="admRetention"
          inputMode="numeric"
          min={LIMITS.retention_days_fewest}
          max={LIMITS.retention_days_most}
          step="1"
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
        />
        <span className="adm-unit">days</span>
        <button type="submit" className="set-mini" disabled={busy || typed.trim() === String(days)}>{busy ? "Setting…" : "Set"}</button>
      </form>
      <div className="set-help">
        How long the mail of someone removed from Stalwart is kept here before it is deleted: at least {LIMITS.retention_days_fewest} days.
      </div>
      {said && <div className="err" role="alert">{said}</div>}
    </section>
  );
}
