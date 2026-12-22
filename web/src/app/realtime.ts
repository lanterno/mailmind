// The event stream says what changed, in ids and counts. Each answer here is to read again what that touches; a list
// refetches in place, so it never yanks the reader or the row you're on, and a list held as the core's view has its view
// hear the change, which sends only the rows that moved (`listsChanged`).
import { useEffect } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { get } from "../lib/api/client";
import type { GetAnswers } from "../lib/api/types";
import { onNewMail, onSnoozeWake } from "../features/assistant/NewMail";
import { onDraftReady } from "../features/compose/draftAhead";
import { givenBackWords } from "../features/compose/tray";
import { givenBack, undoGone } from "../features/mailbox/actions";
import { again as readAgain, listsChanged } from "../features/mailbox/data";
import type { Held } from "../features/mailbox/listView";
import { createStore } from "../lib/store";
import { shortAddress } from "../lib/text";
import { currentRoute } from "./route";

export const newBuild = createStore(false);
const LOADED = document.querySelector<HTMLMetaElement>('meta[name="mailmind-build"]')?.content ?? "";

const MAIL_CHANGED = ["new-mail", "snooze-wake", "mute", "flags-changed", "followup", "undo-done", "commands-changed", "resync"];

export function useRealtime() {
  const qc = useQueryClient();
  useEffect(() => {
    const es = new EventSource("/api/events");
    const again = (key: string, gone?: string) => readAgain(qc, key, gone);
    let digestSoon: ReturnType<typeof setTimeout> | undefined;
    const digestLater = () => {
      clearTimeout(digestSoon);
      digestSoon = setTimeout(() => again("digest"), 400);
    };
    const mail = (gone?: string) => {
      listsChanged(qc, gone);
      again("thread", gone);     // the conversation being read: what came in it, what a person wrote in it, a mark, a move
      again("folders", gone);
      again("screener");
      again("tidy");
      again("stats");      // the counts Curate's card and Settings show, a mark changed elsewhere among what moves them
      digestLater();
    };
    for (const topic of MAIL_CHANGED) es.addEventListener(topic, () => mail());
    // A round of summaries landed: no mail changed, but what needs you and what the AI rates safe to file did, which the
    // lists, the Inbox's tabs, Tidy and the brief's tallies (the digest) count. The folders' counts are of unread mail.
    es.addEventListener("summarized", () => {
      listsChanged(qc);
      again("tidy");
      digestLater();
    });
    // Mail gone from a server, a copy MailMind filed (a draft's, a sent message's), stored by then, or an account removed:
    // the digest, read at once then, takes it off the rail.
    es.addEventListener("reconcile", (e) => {
      const d = JSON.parse((e as MessageEvent<string>).data) as { account?: string; removed?: boolean };
      if (!d.removed || !d.account) return mail();
      mail(d.account);
      clearTimeout(digestSoon);
      again("digest");
    });
    es.addEventListener("folder-synced", (e) => {
      const d = JSON.parse((e as MessageEvent<string>).data) as { account?: string; folder?: string; ok?: boolean };
      if (d.ok) return mail();
      // A read that failed: the list says so and stays. Reading it again would read the folder again, and the end of that
      // would come back here, for as long as the server says no. Retry, or opening the folder again, is a person asking.
      const settled = (failed: boolean) => (list?: Held) => list && { ...list, syncing: false, catchingUp: false, syncFailed: list.syncFailed || (failed && list.syncing) };
      qc.setQueriesData<Held>({ queryKey: ["messages", "folder", d.account, d.folder] }, settled(true));
      qc.setQueriesData<Held>({ queryKey: ["messages", "all"] }, settled(false));
    });
    es.addEventListener("new-mail", (e) => {
      const digest = qc.getQueryData<GetAnswers["/api/digest"]>(["digest"]);
      onNewMail(JSON.parse((e as MessageEvent<string>).data) as object, currentRoute(), Boolean(digest && digest.ai.engine !== "none"), (a) => digest?.aliases?.[a] || shortAddress(a), digest?.accounts ?? []);
    });
    es.addEventListener("snooze-wake", (e) => {
      const digest = qc.getQueryData<GetAnswers["/api/digest"]>(["digest"]);
      onSnoozeWake(JSON.parse((e as MessageEvent<string>).data) as { accounts?: string[]; count?: number }, currentRoute(), digest?.accounts ?? []);
    });
    es.addEventListener("resync", () => again("digest"));
    // An account's server didn't answer, to a sync or to a connection outside one: the status says it is trying again,
    // or can't connect, rather than synced, so the digest that holds it is read again. Nothing else changed.
    es.addEventListener("sync-trouble", () => again("digest"));
    // With the stream down nothing says what changed, so the counts and the tray are read on a timer until it reconnects.
    // A stream refused because the webmail's session ended never comes back on its own, and says nothing of why: the
    // shell is asked, and its 401 sends the browser to sign in as any request's does (client.ts). Any other answer
    // leaves the stream to reconnect as it does.
    let up = false, probing = false;
    es.onopen = () => { up = true; };
    es.onerror = () => {
      up = false;
      if (probing) return;
      probing = true;
      void get("/api/shell").catch(() => undefined).finally(() => { probing = false; });
    };
    const whileDown = (run: () => void, ms: number) => setInterval(() => { if (!up && !document.hidden) run(); }, ms);
    const timers = [
      whileDown(() => again("digest"), 45_000),
      whileDown(() => { again("outbox"); again("pending"); }, 20_000),
    ];
    es.addEventListener("sync-done", (e) => {
      // A first scan stores mail and says no new-mail, since none of it is new: a list already open (All inboxes, say,
      // as a new account's first sync runs) shows it once the sync that stored it ends.
      const d = JSON.parse((e as MessageEvent<string>).data) as { kept?: number; junk?: number };
      if ((d.kept ?? 0) + (d.junk ?? 0) > 0) {
        listsChanged(qc);
        again("thread");
        again("screener");
        again("tidy");
      }
      again("digest");
      again("folders");
      again("documents");
      again("labels");
    });
    es.addEventListener("outbox", () => {
      again("outbox");
      again("pending");
    });
    // A move or a mark is answered once it is accepted, and its server may refuse it after. It is given back then: the
    // page says so, and its lists show the mail as it is.
    es.addEventListener("commands-changed", (e) => {
      again("pending");
      const d = JSON.parse((e as MessageEvent<string>).data) as { given_back?: { op?: string; why?: string } };
      if (d.given_back) givenBack(givenBackWords(d.given_back));
    });
    // Nothing is left to take back of what the core did under a name, whichever client saw to it.
    es.addEventListener("undo-gone", (e) => {
      const { group } = JSON.parse((e as MessageEvent<string>).data) as { group: string };
      undoGone(group);
    });
    es.addEventListener("tasks-changed", () => again("tasks"));
    es.addEventListener("draft-ready", (e) => onDraftReady((JSON.parse((e as MessageEvent<string>).data) as { key?: number }).key));
    es.addEventListener("hello", (e) => {
      const { build } = JSON.parse((e as MessageEvent<string>).data) as { build?: string };
      if (build && build !== LOADED) newBuild.set(true);
    });
    return () => {
      clearTimeout(digestSoon);
      timers.forEach(clearInterval);
      es.close();
    };
  }, [qc]);
}
