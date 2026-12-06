// The bar across the top: the rail's control, search, and the way back to the current app. Each keeps its state in the
// body's classes and the storage keys the current page uses, since the two share a stylesheet and a browser.
import { useEffect, useRef, useState } from "react";
import { ask, doing, runDo, stopAsking, stopDoing, stopTranslating, translateProse } from "../features/assistant/ask";
import { readsAsProse } from "../features/assistant/prose";
import { composing } from "../features/compose/compose";
import { OutboxButton } from "../features/compose/Outbox";
import { searchScope } from "../features/mailbox/data";
import { setReadFocus } from "../features/reader/Reader";
import type { Mailbox } from "../features/mailbox/useMailbox";
import { helpOpen } from "../features/status/Help";
import { SoonPill, StatusPill } from "../features/status/Status";
import { aiOffered } from "../lib/ai";
import { csrfToken } from "../lib/api/client";
import { useShell } from "../lib/api/shell";
import { AdminButton } from "../features/admin";
import { createStore, store, stored } from "../lib/store";
import { shownLight } from "../lib/prefs";
import { nextTheme, setTheme, theme, THEME_LABEL, themeSaid } from "../lib/theme";
import { toast } from "../lib/toast";
import { Icon } from "../lib/ui/Icon";
import { currentRoute, go, type ListSource } from "./route";
import { useLayer } from "../lib/backTrap";
import { SuggestMenu, useSuggestions, type Offer } from "./SearchSuggest";
import { SignedIn } from "./SignedIn";

// Wide windows: the control switches the rail between icons and icons with names. Narrower: it opens it as a drawer.
const docked = matchMedia("(min-width:1101px)");
const railWide = createStore(stored("mm_rail") === "wide");
const railOpen = createStore(false);

export function toggleRail() {
  setReadFocus(false);   // asking for the folders means leaving focus reading
  if (docked.matches) {
    const wide = !railWide.get();
    railWide.set(wide);
    store("mm_rail", wide ? "wide" : "narrow");
  } else railOpen.set(!railOpen.get());
}
export const closeRailDrawer = () => railOpen.set(false);

function useDocked() {
  const [is, setIs] = useState(docked.matches);
  useEffect(() => {
    const change = () => {
      setIs(docked.matches);
      closeRailDrawer();
    };
    docked.addEventListener("change", change);
    return () => docked.removeEventListener("change", change);
  }, []);
  return is;
}

function RailToggle() {
  const isDocked = useDocked();
  const wide = railWide.useValue();
  const open = railOpen.useValue();
  useEffect(() => void document.body.classList.toggle("rail-wide", wide), [wide]);
  useEffect(() => void document.body.classList.toggle("rail-open", open), [open]);
  const label = isDocked ? (wide ? "Show folder icons only" : "Show folder names") : "Folders";
  return (
    <button className="railtoggle" id="railToggle" title="Folders — icons ⇄ names ([)" aria-label={label} aria-controls="rail" aria-expanded={isDocked ? wide : open} onClick={toggleRail}>
      <Icon name="sidebar" />
    </button>
  );
}

export function RailScrim() {
  const open = railOpen.useValue();
  useLayer(open, closeRailDrawer);
  // eslint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/no-static-element-interactions -- a click away from the drawer: Back closes it from the keyboard (useLayer)
  return <div className={open ? "scrim on" : "scrim"} onClick={closeRailDrawer} />;
}

// The box's text, so finishing a bulk action can clear it.
const searchText = createStore("");
export const clearSearchBox = () => searchText.set("");
export const clearCommandFromBox = () => { if (searchText.get().startsWith("!")) searchText.set(""); };   // not a search you had there

// The compact top bar keeps search behind an icon; open, it spans the bar until cleared or cancelled.
const folded = createStore(true);
const compactTop = matchMedia("(max-width:760px)");
export function openSearchBar() {
  if (compactTop.matches) folded.set(false);
  document.querySelector<HTMLInputElement>("#search")?.focus();
}

export function TopBar({ m, readOnly }: { m: Mailbox; readOnly: boolean }) {
  const { source } = m;
  const shell = useShell();
  const current = theme.useValue(), light = shownLight.useValue();
  const input = useRef<HTMLInputElement>(null);
  const query = source?.kind === "search" ? source.q : "";
  const text = searchText.useValue(), setText = searchText.set;
  const [shown, setShown] = useState(query);
  const isFolded = folded.useValue(), setFolded = folded.set;
  if (query !== shown) {     // the URL moved (Back, a rail click): the box follows it
    setShown(query);
    setText(query);
  }
  useEffect(() => {
    document.body.classList.toggle("search-open", !isFolded);
    if (!isFolded) input.current?.focus();     // only now is it on screen
  }, [isFolded]);
  const home: ListSource | null = source?.kind === "search"
    ? source.account ? { kind: "folder", account: source.account, folder: "INBOX" } : { kind: "allInboxes" }
    : null;
  const account = source?.kind === "folder" || source?.kind === "search" ? source.account : "";
  const asks = aiOffered(m.digest?.ai);     // AI turned off: the box only searches, and ? and ! are words like any other
  useEffect(() => {
    if (asks) return;
    stopAsking();     // turned off with an answer, a plan or a translation on screen or on its way: it goes, and its Ask again
    stopDoing();
    stopTranslating();
  }, [asks]);
  const suggest = useSuggestions(input);
  const leave = () => {
    setText("");
    suggest.close();
    stopAsking();
    stopTranslating();
    setFolded(true);
    input.current?.blur();
    if (home) go({ source: home, opened: null });
  };
  // A search goes where the last one was: a search held to a conversation stays held to it until you take that away.
  const searchFor = (q: string, within = source?.kind === "search" && source.thread ? { id: source.thread, account: source.account } : undefined) => {
    suggest.close();
    stopAsking();
    if (within) return go({ source: { kind: "search", q, account: within.account, thread: within.id }, opened: m.opened });
    go({ source: { kind: "search", q, account }, opened: null });
    if (!m.digest || m.digest.ai.engine === "none" || !readsAsProse(q)) return;
    void translateProse(q, (filter) => {
      const now = currentRoute().source;
      if (now?.kind === "search" && now.q === q) go({ source: { kind: "search", q: filter, account, asked: q }, opened: null }, { replace: true });
    });
  };
  const inConversation = (value: string): Offer | undefined => {
    const q = value.trim();
    if (!m.conversation || !q || /^[?!]/.test(q)) return undefined;
    return { value: q, label: `“${q}” in this conversation only`, detail: "", complete: true, conversation: m.conversation };
  };
  const take = (offer: Offer, run: boolean) => {
    suggest.close();
    setText(offer.value);
    if (!offer.complete) suggest.lookUp(offer.value);       // an operator: on to its values
    else if (run) searchFor(offer.value.trim(), offer.conversation);
  };
  return (
    <header className="top">
      <div className="r1">
        <RailToggle />
        <div className="brand">
          <svg viewBox="0 0 32 32" aria-hidden="true" focusable="false">
            <circle cx="24.5" cy="7.5" r="3.2" fill="var(--sun)" />
            <path d="M3 18.5 17.5 9.5 14 19z" fill="var(--primary)" />
            <path d="M3 18.5 14 19l14.5-8L19 24.5z" fill="color-mix(in srgb,var(--primary) 62%,var(--bg))" />
            <path d="M14 19 19 24.5l-5.2 2.2z" fill="color-mix(in srgb,var(--primary) 82%,black)" />
          </svg>
          <span>Mail<b>Mind</b></span>
        </div>
        <input
          ref={input}
          className="search"
          id="search"
          placeholder={asks ? "Ask a question (start with ?) or search — is:unread, from:amazon" : "Search — is:unread, from:amazon"}
          aria-label="Search"
          role="combobox"
          aria-autocomplete="list"
          aria-expanded={suggest.items.length > 0}
          aria-controls={suggest.listId}
          aria-activedescendant={suggest.activeId}
          autoComplete="off"
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            suggest.lookUp(e.target.value, inConversation(e.target.value));
          }}
          onBlur={() => {
            suggest.close();
            if (!text.trim()) setFolded(true);
          }}
          onKeyDown={(e) => {
            if (suggest.onKey(e, take)) return;
            if (e.key === "Escape") leave();
            else if (e.key === "Enter") {
              suggest.close();
              const q = text.trim();
              const words = q.slice(1).trim();
              if (!asks) {
                if (q) searchFor(q);
                else leave();
              } else if (q.startsWith("?") && words) void ask(words, searchScope.get() === "account" && account ? account : "all");
              else if (q.startsWith("!")) {
                stopAsking();
                if (words) void runDo(words, (filter) => go({ source: { kind: "search", q: filter, account }, opened: null }));
                else doing.set({ state: "intro" });
              } else if (q && !q.startsWith("?")) searchFor(q);
              else leave();
            }
          }}
        />
        <SuggestMenu box={suggest.box} items={suggest.items} at={suggest.at} take={take} />
        <button className="tbtn search-x" onMouseDown={(e) => e.preventDefault()} onClick={leave}>Cancel</button>
        <button
          className="tbtn icon search-tog"
          title={asks ? "Search or ask your inbox (/)" : "Search your inbox (/)"}
          aria-label={asks ? "Search or ask your inbox" : "Search your inbox"}
          onClick={() => setFolded(false)}
        >
          <Icon name="search" />
        </button>
        <div className="tools">
          <SoonPill m={m} />
          <StatusPill m={m} />
          <button className="tbtn" id="composeBtn" title="Compose (c)" aria-label="Compose" onClick={() => composing.open({ mode: "new" })}><Icon name="pen" /><span className="tb-lbl"> Compose</span><kbd className="tb-kbd">c</kbd></button>
          <OutboxButton readOnly={readOnly} />
          <button className="tbtn icon" id="helpBtn" title="Keyboard help (?)" aria-label="Keyboard help" onClick={() => helpOpen.set(true)}><Icon name="keyboard" /></button>
          <button className="tbtn icon" id="settingsBtn" title="Settings — manage connections (,)" aria-label="Settings" onClick={m.openSettings}><Icon name="sliders" /></button>
          <button className="tbtn icon" id="themeBtn" aria-label={`Theme: ${THEME_LABEL[current]} — switch to ${THEME_LABEL[nextTheme(current)]}`} title="Automatic, Day, Dusk or Night" onClick={() => { const t = nextTheme(current); setTheme(t); toast(themeSaid(t)); }}>
            <Icon name={light === "day" ? "sun" : light === "dusk" ? "dusk" : "moon"} />
          </button>
          <AdminButton />
          <SignedIn shell={shell} token={csrfToken()} />
        </div>
      </div>
    </header>
  );
}
