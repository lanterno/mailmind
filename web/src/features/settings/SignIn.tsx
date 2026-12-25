// Signing in to a connection with its provider, in place of a password. The provider's page opens in a tab of its own, and its
// answer goes back to MailMind on this computer, never to this page, which asks how the sign-in stands until it is over.
import { useCallback, useEffect, useEffectEvent, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { get, post, refusalOf } from "../../lib/api/client";
import type { GetAnswers, PostAnswers, SignInWith } from "../../lib/api/types";
import { Icon } from "../../lib/ui/Icon";

export const SIGNS_IN_WITH = { microsoft: "Microsoft" } as const satisfies Record<SignInWith, string>;
const ASK_EVERY_MS = 1000;

type Begun = PostAnswers["/api/accounts/sign-in"];
type Stands = GetAnswers["/api/accounts/sign-in"];

// `help` is a page that helps before any trouble; one that failed may name another.
export function SignIn({ email, provider, again, help, done }: { email: string; provider: SignInWith; again?: boolean; help?: Stands["link"]; done: (says: string | null) => void }) {
  const name = SIGNS_IN_WITH[provider];
  const [begun, setBegun] = useState<Begun | null>(null);
  const [refused, setRefused] = useState("");
  const stands = useQuery({
    queryKey: ["signIn", begun?.id],
    queryFn: () => get(`/api/accounts/sign-in?id=${encodeURIComponent(begun?.id ?? "")}`),
    enabled: begun !== null,
    refetchInterval: (query) => (["done", "failed"].includes(query.state.data?.state ?? "") || query.state.error ? false : ASK_EVERY_MS),
    refetchIntervalInBackground: true,          // this tab is behind the provider's as the person signs in
    retry: false,
    gcTime: 0,
  });
  const state = begun ? stands.data?.state ?? "waiting" : null;
  const failed = refused || (stands.isError ? refusalOf(stands.error)?.detail || "MailMind didn’t answer. Try again." : state === "failed" ? stands.data?.says ?? "" : "");
  const over = useEffectEvent(() => done(stands.data?.says ?? null));
  useEffect(() => {
    if (state === "done") over();
  }, [state]);
  const id = begun?.id;
  const end = useCallback(() => {
    if (id) void post("/api/accounts/sign-in/end", { id }).catch(() => {});
  }, [id]);
  // A sign-in left is given up, so nothing is saved that the person went away from.
  useEffect(() => end, [end]);
  const start = async () => {
    setRefused("");
    setBegun(null);
    try {
      const it = await post("/api/accounts/sign-in", { with: provider, email });
      setBegun(it);
      window.open(it.url, "_blank", "noopener,noreferrer");
    } catch (e) {
      setRefused(refusalOf(e)?.detail || `MailMind couldn’t start the sign-in. Try again.`);
    }
  };
  if (begun && !failed) {
    return (
      <div className="set-signin" role="status">
        <span className="set-status run">{state === "checking" ? "Checking that your mail opens…" : `Sign in on ${name}’s page, then come back here.`}</span>
        {state === "waiting" && (
          <>
            <a className="set-mini set-next" href={begun.url} target="_blank" rel="noopener noreferrer">Open {name}’s page again <Icon name="external" /></a>
            <button type="button" className="set-mini" onClick={() => setBegun(null)}>Stop</button>
          </>
        )}
      </div>
    );
  }
  const link = (state === "failed" ? stands.data?.link : null) ?? help;
  return (
    <div className="set-signin">
      <button type="button" className="abtn prim" disabled={!email.includes("@")} onClick={() => void start()}>{again ? "Sign in again" : `Sign in with ${name}`}</button>
      {link && <a className="set-mini set-next" href={link.url} target="_blank" rel="noopener noreferrer">{link.words} <Icon name="external" /></a>}
      {failed && <span className="set-status err" role="alert">✕ {failed}</span>}
    </div>
  );
}
