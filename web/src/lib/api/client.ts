// The page's way to the API: same origin, the CSRF token on every request, and an error that says what went wrong.
// Paths and answers are typed from types.ts, which reads them off schema.gen.ts: `just gen-api` writes that from the routes' schemas.
import type { GetAnswers, PostAnswers, PostBodies } from "./types";

export const AI_OVER_HEADER = "X-MailMind-AI-Over-Limit";

export interface OverLimit { spent_micros?: number; limit_micros?: number }

// What a failure answers: a problem document (RFC 9457). `detail` is what a person is told, `type` names the kind of problem
// (`about:blank` where the status says it all), and the rest is what the page acts on: `over_limit`, `ai_off`, `busy` and the like.
export interface Problem {
  type?: string;
  title?: string;
  status?: number;
  detail?: string;
  [extension: string]: unknown;
}

export class ApiError extends Error {
  readonly status: number;
  readonly type: string;
  readonly detail: string;       // "" where the server left the words to the page
  readonly problem: Problem;     // the whole of it, for what else it says
  readonly overLimit: boolean;
  readonly aiOff: boolean;
  readonly busy: boolean;
  readonly readOnly: boolean;
  readonly conflict: boolean;
  readonly retry: boolean;

  constructor(status: number, problem: Problem) {
    const said = typeof problem.detail === "string" ? problem.detail : "";
    super(said || `HTTP ${status}`);
    this.name = "ApiError";
    this.status = status;
    this.type = typeof problem.type === "string" ? problem.type : "about:blank";
    this.detail = said;
    this.problem = problem;
    this.overLimit = problem["over_limit"] === true;
    this.aiOff = problem["ai_off"] === true;
    this.busy = problem["busy"] === true;
    this.readOnly = problem["read_only"] === true;
    this.conflict = problem["conflict"] === true;
    this.retry = problem["retry"] === true;
  }
}

// The server's no: a 4xx, in words for a person where it has some. A 5xx, or no answer at all, is the page's to word.
export function refusalOf(e: unknown): ApiError | null {
  return e instanceof ApiError && e.status >= 400 && e.status < 500 ? e : null;
}

// What the server says of a failure it has words for: its no, or that a mail server it asked couldn't be reached (502).
export const saidOf = (e: unknown): string => (refusalOf(e) ?? (e instanceof ApiError && e.status === 502 ? e : null))?.detail ?? "";

export interface ApiOptions extends RequestInit {
  // At the daily AI limit: asked for a request a person started. Return true to send it again over the limit.
  // One the page makes on its own leaves this out and gets the 402 as an ApiError (overLimit).
  askOverLimit?: (answer: OverLimit) => Promise<boolean>;
}

export function csrfToken(doc: Document = document): string {
  return doc.querySelector<HTMLMetaElement>('meta[name="csrf"]')?.content ?? "";
}

async function problemOf(r: Response): Promise<Problem> {
  try {
    const parsed: unknown = await r.json();
    return parsed !== null && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as Problem) : {};
  } catch {
    return {};
  }
}

// The webmail's answer to a request whose session has ended, or that never had one: a 401 of this type, naming in `login`
// where to sign in.
export const SIGN_IN_PROBLEM = "/problems/sign-in";
const SIGN_IN = "/auth/login";
// When this tab last went to sign in, kept for the way back. A sign-in that comes back to another 401 within the minute
// goes nowhere: the page stays and says what failed, rather than go round the provider for ever.
const SENT_KEY = "mm_sign_in_sent";
const AGAIN_AFTER_MS = 60_000;

let leaving = false;
let sentLately = sentAt() > 0;

function sentAt(): number {
  try {
    return Number(sessionStorage.getItem(SENT_KEY)) || 0;
  } catch {
    return 0;
  }
}

function markSent(at: number | null) {
  try {
    if (at === null) sessionStorage.removeItem(SENT_KEY);
    else sessionStorage.setItem(SENT_KEY, String(at));
  } catch { /* a storage that refuses: the minute isn't kept */ }
}

// Whether `problem` asks to sign in.
export const asksSignIn = (status: number, problem: Problem) => status === 401 && problem.type === SIGN_IN_PROBLEM;

// The browser sent to sign in, to come back to the page as it is now (its path and query), once: true when it is on its
// way, false when it went a moment ago and came back to the same answer.
export function goSignIn(problem: Problem = {}): boolean {
  if (leaving) return true;
  const now = Date.now();
  if (now - sentAt() < AGAIN_AFTER_MS) return false;
  markSent(now);
  sentLately = true;
  leaving = true;
  const login = typeof problem["login"] === "string" && /^\/(?!\/)/.test(problem["login"]) ? problem["login"] : SIGN_IN;
  location.assign(`${login}?next=${encodeURIComponent(location.pathname + location.search)}`);
  return true;
}

// The way the page leaves: never settles, so nothing shows a failure while the browser goes.
const away = () => new Promise<never>(() => {});

export async function request<T>(path: string, options: ApiOptions = {}): Promise<T> {
  const { askOverLimit, ...init } = options;
  const headers = new Headers(init.headers);
  headers.set("X-CSRF-Token", csrfToken());
  const r = await fetch(path, { ...init, headers });
  if (r.ok) {
    if (sentLately) {     // signed in again: a session that ends later sends the browser to sign in once more
      sentLately = false;
      markSent(null);
    }
    return (await r.json()) as T;
  }
  const e = new ApiError(r.status, await problemOf(r));
  if (asksSignIn(r.status, e.problem) && goSignIn(e.problem)) return away();
  if (r.status === 402 && e.overLimit && askOverLimit && !headers.has(AI_OVER_HEADER) && (await askOverLimit(e.problem as OverLimit))) {
    headers.set(AI_OVER_HEADER, "allow");
    return request<T>(path, { ...init, headers });
  }
  throw e;
}

// A path of the API, and a query if it has one.
type WithQuery<P extends string> = P | `${P}?${string}`;

type RouteOf<Answers, Path extends string> = {
  [P in keyof Answers & string]: Path extends WithQuery<P> ? P : never;
}[keyof Answers & string];

export function get<Path extends WithQuery<keyof GetAnswers & string>>(path: Path, options?: ApiOptions) {
  return request<GetAnswers[RouteOf<GetAnswers, Path>]>(path, options);
}

export function post<Path extends WithQuery<keyof PostAnswers & string>>(path: Path, body: PostBodies[RouteOf<PostAnswers, Path>], options: ApiOptions = {}) {
  const headers = new Headers(options.headers);
  headers.set("Content-Type", "application/json");
  return request<PostAnswers[RouteOf<PostAnswers, Path>]>(path, { ...options, method: "POST", headers, body: JSON.stringify(body) });
}
