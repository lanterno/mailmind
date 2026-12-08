// Which rows of a list held as the core's view are on screen, by their places, from the rows drawn (`options`, each with
// its place in `data-at`) and where the screen is. Where it is over rows the page doesn't hold, their places are reckoned at
// `tall` each from the drawn rows' edges, or from `start`, where the list's first row would be.
export function onScreen(options: { at: number; top: number; bottom: number }[], screen: { top: number; bottom: number }, start: number, tall: number, total: number): { first: number; count: number } | null {
  if (total <= 0) return null;
  const per = Math.max(1, Math.ceil((screen.bottom - screen.top) / tall) + 1);
  const head = options[0], tail = options.at(-1);
  let first: number, count: number;
  if (!head || !tail || screen.top < head.top && head.at > 0) {
    first = Math.floor((screen.top - start) / tall);
    count = per;
  } else if (screen.top >= tail.bottom) {
    first = tail.at + 1 + Math.floor((screen.top - tail.bottom) / tall);
    count = per;
  } else {
    const shown = options.filter((o) => o.bottom > screen.top && o.top < screen.bottom);
    first = shown[0]?.at ?? head.at;
    const last = shown.at(-1)?.at ?? first;
    count = last - first + 1 + Math.max(0, Math.ceil((screen.bottom - tail.bottom) / tall));
  }
  first = Math.max(0, Math.min(total - 1, first));
  return { first, count: Math.max(1, Math.min(count, total - first)) };
}
