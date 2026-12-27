// How a mail looks in its frame, where its frame loads it from, and the whole document a composer's quote shows. A body's
// document comes from the server with no style of its own, so its look is the page's to give and a change of it fetches
// nothing. Pure, given the theme's colors.
import { copyQuery, type Copy } from "../../lib/copy";

// Dark mail's colors, the night theme's whichever theme the app is in.
export interface NightColors { bg: string; ink: string; primaryInk: string; lineHi: string; mute: string }
export interface FrameTheme { light: boolean; night: NightColors }
export interface MailPrefs { colors: "auto" | "dark" | "original"; font: string; lineHeight: number; sizePx: number }
// What a frame's document is given: a stylesheet, and whether the mail is inverted to darken it. `sheet`: it stands on a sheet of its
// own, not on the pane's paper. `pad`: what the frame is taller than its measured content by, the body's margins, which that leaves out.
export interface Look { css: string; inverted: boolean; sheet: boolean; pad: number }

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

// What rich mail is set in where its sender set nothing: the reading face at its middle size.
const LETTER_FACE = '"Nunito Sans",-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif', LETTER_SIZE = 16.5;

// `mm-held` is a picture held back, which `wordsForHeld` in MailFrame.tsx leaves its words of.
const MEDIA = "img{max-width:100%;height:auto;max-height:8000px}table{max-width:100%}.mm-held{font:12px/1.4 -apple-system,BlinkMacSystemFont,\"Segoe UI\",Arial,sans-serif;color:#8a8a8a}";

// A mail its sender laid out (the server's `designed`: a receipt, a newsletter) is a white sheet of its own in every light, in its
// own colours and type, with a browser's plain defaults under what it doesn't say, as the Mac shows one. Its margin is padding,
// which a mail that fills its page sets to none.
const SHEET = `html{background:#ffffff}body{margin:0;padding:16px;font:15px/1.5 -apple-system,BlinkMacSystemFont,"Helvetica Neue",Arial,sans-serif;color:#1a1a1a;overflow-wrap:break-word;display:flow-root}a{color:#0b66c3}${MEDIA}blockquote{border-left:3px solid #ccc;margin:0 0 0 4px;padding-left:12px;color:#555}${QUOTE}`;

// The smallest a mail laid out wider than its frame is drawn: past it the words can't be read, and the frame scrolls across the rest.
const LEAST_ZOOM = 0.5;

// How much smaller a mail laid out `laidOut` pixels wide is drawn in a frame `frame` wide to show whole, or 1 for one never wider
// than its frame (null).
export function frameZoom(frame: number, laidOut: number | null): number {
  if (laidOut === null || laidOut <= 0 || frame <= 0) return 1;
  return Math.min(1, Math.max(LEAST_ZOOM, frame / laidOut));
}

// What a letter and plain text are set in where the paper under them is the pane's: a line a comfortable height, the body holding its
// first and last children's margins, so the height the frame measures takes them in.
const prose = (margin: number, type: string, ink: string, link: string, line: string, quoted: string) =>
  `body{margin:${margin}px;font:${type};color:${ink};overflow-wrap:break-word;display:flow-root}a{color:${link}}blockquote{border-left:2px solid ${line};margin:0 0 0 2px;padding-left:14px;color:${quoted}}`;

// Plain text and a letter lie on the pane's own paper, the frame clear over it, in the reading face. A mail darker or lighter than the
// light the app is in is a sheet of its own, with a margin, which the reader rounds; so is one its sender laid out.
export function lookOf(isHtml: boolean, prefs: MailPrefs, theme: FrameTheme, designed = false): Look {
  const dark = isDark(isHtml, prefs, theme), { night } = theme;
  if (isHtml && designed && !dark) return { inverted: false, sheet: true, pad: 2, css: SHEET };
  const sheet = dark === theme.light, margin = sheet ? 14 : 0, pad = 2 * margin + 2;
  // Rich mail keeps the sender's own type; where it sets none it reads in the reading face, whatever plain text is set in.
  const type = isHtml ? `${LETTER_SIZE}px/1.6 ${LETTER_FACE}` : `${prefs.sizePx}px/${prefs.lineHeight} ${prefs.font}`;
  // Invert the mail to darken its usually light backgrounds, and invert media back so photos stay true.
  if (isHtml && dark) return { inverted: true, sheet, pad, css: `html{background:${sheet ? night.bg : "transparent"}}body{margin:${margin}px;font:${type};overflow-wrap:break-word;display:flow-root}.mm-dark{filter:invert(.92) hue-rotate(180deg)}.mm-dark img,.mm-dark picture,.mm-dark video,.mm-dark svg,.mm-dark [style*=background-image]{filter:invert(1) hue-rotate(180deg)}${MEDIA}${QUOTE}` };
  if (isHtml && sheet) return { inverted: false, sheet, pad, css: `html{background:#ffffff}${prose(margin, type, "#1a1a1a", "#0b66c3", "#ccc", "#555")}${MEDIA}${QUOTE}` };
  const colours = dark ? prose(margin, type, night.ink, night.primaryInk, night.lineHi, night.mute) : prose(margin, type, "#24221E", "#2D4B70", "#D5C9B1", "#625B4D");
  const paper = `html{background:${sheet ? (dark ? night.bg : "#FFFDF8") : "transparent"}}`;
  return { inverted: false, sheet, pad, css: `${paper}${colours}${isHtml ? MEDIA : "pre{white-space:pre-wrap;font:inherit;margin:0}"}${QUOTE}` };
}

// The sanitized message a reply quotes, as a srcdoc. It holds no remote image, and the page's policy, which this inherits, would refuse one.
export function quoteDoc(html: string, prefs: MailPrefs, theme: FrameTheme): string {
  const { css, inverted } = lookOf(true, prefs, theme);
  return `<!doctype html><html lang="en"><head><meta charset=utf-8><base target="_blank">${HEAD}<style>${css}body{margin:14px}</style></head><body${inverted ? ' class="mm-dark"' : ""}>${html}</body></html>`;
}
