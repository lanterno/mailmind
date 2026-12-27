// The reading face, for a mail's frame. The page's fonts don't reach into a frame, and the policy its document carries takes a font
// from a data: URL alone, so the page fetches its own font files, each once, and writes those the mail's letters need into its style.
const FAMILY = "Nunito Sans";

const files = new Map<string, Promise<string>>();

function dataUrl(url: string): Promise<string> {
  const kept = files.get(url);
  if (kept) return kept;
  const read = fetch(url).then(async (r) => {
    if (!r.ok) throw new Error(`the font answered ${r.status}`);
    const file = await r.blob();
    return new Promise<string>((done, failed) => {
      const reader = new FileReader();
      reader.onload = () => done(String(reader.result));
      reader.onerror = () => failed(reader.error ?? new Error("the font couldn't be read"));
      reader.readAsDataURL(file);
    });
  });
  files.set(url, read);
  read.catch(() => files.delete(url));     // asked for again with the next mail
  return read;
}

// Whether `text` holds a letter of a font file's `unicode-range` ("U+0-FF, U+131").
export function inRange(range: string, text: string): boolean {
  const spans = range.split(",").map((r) => {
    const [from = "0", to = from] = r.trim().replace(/^U\+/i, "").split("-");
    return `\\u{${from}}-\\u{${to}}`;
  });
  return new RegExp(`[${spans.join("")}]`, "u").test(text);
}

// The page's own rules for the face, upright: its stylesheet names the files, which a build names anew.
function rules(): CSSFontFaceRule[] {
  return [...document.styleSheets].flatMap((sheet) => [...sheet.cssRules])
    .filter((rule): rule is CSSFontFaceRule => rule instanceof CSSFontFaceRule)
    .filter(({ style }) => style.getPropertyValue("font-family").replace(/["']/g, "") === FAMILY && style.getPropertyValue("font-style") !== "italic");
}

// The rules that set `text` in the reading face, each with its file in it; none where a file can't be read, and the system's face
// stands in.
export async function faceFor(text: string): Promise<string> {
  const wanted = rules().filter(({ style }) => inRange(style.getPropertyValue("unicode-range"), text));
  const written = await Promise.all(wanted.map(async ({ cssText, parentStyleSheet }) => {
    const [whole, url] = /url\("?([^")]+)"?\)/.exec(cssText) ?? [];
    if (!whole || !url) return "";
    return cssText.replace(whole, `url("${await dataUrl(new URL(url, parentStyleSheet?.href ?? location.href).href)}")`);
  }));
  return written.join("");
}
