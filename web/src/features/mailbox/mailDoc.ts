// How a mail looks in its frame, where its frame loads it from, and the whole document a composer's quote shows. A body's
// document comes from the server with no style of its own, so its look is the page's to give and a change of it fetches
// nothing. Pure, given the theme's colors.
import { copyQuery, type Copy } from "../../lib/copy";

// Dark mail's colors, the night theme's whichever theme the app is in.
export interface NightColors { bg: string; ink: string; primaryInk: string; lineHi: string; mute: string }
export interface FrameTheme { light: boolean; panel: string; night: NightColors }
export interface MailPrefs { colors: "auto" | "dark" | "original"; font: string; lineHeight: number; sizePx: number }
// What a frame's document is given: a stylesheet, and whether the mail is inverted to darken it.
export interface Look { css: string; inverted: boolean }

const POLICY = "default-src 'none'; script-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-src 'none'; child-src 'none'; connect-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:;";
const HEAD = `<meta http-equiv="Content-Security-Policy" content="${POLICY}"><meta name="referrer" content="no-referrer">`;
const QUOTE = "details.mm-quote{margin:10px 0}details.mm-quote>summary{cursor:pointer;list-style:none;color:#8a8a8a;font-size:12px;padding:3px 9px;border:1px solid #8a8a8a66;border-radius:6px;display:inline-block}details.mm-quote>summary::-webkit-details-marker{display:none}details.mm-quote[open]>summary{margin-bottom:8px}";

// A copy's document: the message's key, the folder of the copy and its uid there, which name no other copy however its row
// moves.
export const bodyUrl = (copy: Copy, images: boolean) => `/api/message/body.html?${copyQuery(copy)}&images=${images ? 1 : 0}`;

export function foldPlainQuote(t: string): { head: string; quoted: string } | null {
  const lines = t.split("\n");
  let at = lines.findIndex((l) => /^\s*(On\s.+\bwrote:|-{2,}\s*Original Message\s*-{2,}|_{10,}|From:\s)/.test(l));
  if (at < 0) {
    let j = lines.length - 1;
    while (j >= 0 && !lines[j]!.trim()) j--;
    if (j >= 0 && /^\s*>/.test(lines[j]!)) {
      while (j >= 0 && (/^\s*>/.test(lines[j]!) || !lines[j]!.trim())) j--;
      at = j + 1;
    }
  }
  if (at <= 0 || !lines.slice(0, at).join("").trim()) return null;
  return { head: lines.slice(0, at).join("\n"), quoted: lines.slice(at).join("\n") };
}

const isDark = (isHtml: boolean, p: MailPrefs, t: FrameTheme) =>
  p.colors !== "auto" ? p.colors === "dark" : t.light ? false : !isHtml;

// A mail its sender laid out (the server's `designed`: a receipt, a newsletter) is a white sheet of its own in every light, in its
// own colours and type, with a browser's plain defaults under what it doesn't say, as the Mac shows one. Its margin is padding,
// which a mail that fills its page sets to none.
const SHEET = `html{background:#ffffff}body{margin:0;padding:16px;font:15px/1.5 -apple-system,BlinkMacSystemFont,"Helvetica Neue",Arial,sans-serif;color:#1a1a1a;overflow-wrap:break-word;display:flow-root}a{color:#0b66c3}img{max-width:100%;height:auto;max-height:8000px}table{max-width:100%}blockquote{border-left:3px solid #ccc;margin:0 0 0 4px;padding-left:12px;color:#555}${QUOTE}`;

// The smallest a mail laid out wider than its frame is drawn: past it the words can't be read, and the frame scrolls across the rest.
const LEAST_ZOOM = 0.5;

// How much smaller a mail laid out `laidOut` pixels wide is drawn in a frame `frame` wide to show whole, or 1 for one never wider
// than its frame (null).
export function frameZoom(frame: number, laidOut: number | null): number {
  if (laidOut === null || laidOut <= 0 || frame <= 0) return 1;
  return Math.min(1, Math.max(LEAST_ZOOM, frame / laidOut));
}

export function lookOf(isHtml: boolean, prefs: MailPrefs, theme: FrameTheme, designed = false): Look {
  const dark = isDark(isHtml, prefs, theme);
  // Invert the mail to darken its usually light backgrounds, and invert media back so photos stay true.
  if (isHtml && dark) return { inverted: true, css: `html{background:${theme.night.bg}}body{margin:14px;overflow-wrap:break-word}.mm-dark{filter:invert(.92) hue-rotate(180deg)}.mm-dark img,.mm-dark picture,.mm-dark video,.mm-dark svg,.mm-dark [style*=background-image]{filter:invert(1) hue-rotate(180deg)}img{max-width:100%;height:auto;max-height:8000px}table{max-width:100%}${QUOTE}` };
  if (isHtml && designed) return { inverted: false, css: SHEET };
  if (isHtml) return { inverted: false, css: `body{font:15px/1.6 -apple-system,Segoe UI,Roboto,sans-serif;color:#1a1a1a;background:${theme.light ? theme.panel : "#ffffff"};margin:14px;overflow-wrap:break-word}a{color:#0b66c3}img{max-width:100%;height:auto;max-height:8000px}blockquote{border-left:3px solid #ccc;margin:0 0 0 4px;padding-left:12px;color:#555}table{max-width:100%}${QUOTE}` };
  const { night } = theme;
  const ink = dark ? night.ink : "#24221E", bg = dark ? night.bg : "#FFFDF8", link = dark ? night.primaryInk : "#2D4B70";
  return { inverted: false, css: `body{margin:14px;color:${ink};background:${bg};overflow-wrap:break-word}a{color:${link}}pre{white-space:pre-wrap;font:${prefs.sizePx}px/${prefs.lineHeight} ${prefs.font};margin:0}blockquote{border-left:3px solid ${dark ? night.lineHi : "#D5C9B1"};margin:0 0 0 4px;padding-left:12px;color:${dark ? night.mute : "#625B4D"}}${QUOTE}` };
}

// The sanitized message a reply quotes, as a srcdoc. It holds no remote image, and the page's policy, which this inherits, would refuse one.
export function quoteDoc(html: string, prefs: MailPrefs, theme: FrameTheme): string {
  const { css, inverted } = lookOf(true, prefs, theme);
  return `<!doctype html><html lang="en"><head><meta charset=utf-8><base target="_blank">${HEAD}<style>${css}</style></head><body${inverted ? ' class="mm-dark"' : ""}>${html}</body></html>`;
}
