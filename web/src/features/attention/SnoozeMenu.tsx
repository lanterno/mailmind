// When to bring it back: a preset, by click or by its digit, or a time of your own. One menu for the open message, a
// conversation and a marked set; whatever asks for it says what it's about and where to hang it.
import { useQuery } from "@tanstack/react-query";
import { Dialog, Popover } from "react-aria-components";
import { get } from "../../lib/api/client";
import type { RowName, SnoozeWhen } from "../../lib/contract";
import { createStore } from "../../lib/store";
import { useDigitKeys, useFocusFirst } from "../../lib/ui/menuKeys";
import { snoozePresets, wakeWords } from "./presets";

export interface SnoozeAsk { about: RowName[]; anchor: Element | null; canUnsnooze: boolean; from?: "card" }
export const snoozeAsk = createStore<SnoozeAsk | null>(null);

// A verb the window is too narrow to show opens under ⋯.
export function visibleAnchor(el: Element | null): Element | null {
  return el?.getClientRects().length ? el : document.querySelector("#reader .rd-more") ?? el;
}

function Choices({ ask, pick, unsnooze }: { ask: SnoozeAsk; pick: (when: SnoozeWhen) => void; unsnooze: () => void }) {
  const inside = useFocusFirst<HTMLDivElement>();
  // As they stand as the menu opens: Later today says so once it means the next morning.
  const now = new Date();
  const presets = snoozePresets(now);
  // When each wakes, as the server works it out as the menu opens: kept no longer than the menu, since Later today moves on.
  const wakes = useQuery({ queryKey: ["snoozePresets"], queryFn: () => get("/api/snooze/presets"), gcTime: 0 }).data?.presets ?? [];
  const until = new Map(wakes.map((w) => [w.preset, w.until]));
  useDigitKeys(presets.length, (i) => pick({ preset: presets[i]![0] }));
  return (
    <div ref={inside} className="rac-col">
      {presets.map(([key, label], i) => {
        const when = until.get(key);
        return (
          <button key={key} data-preset={key} onClick={() => pick({ preset: key })}>
            <span className="snz-n">{i + 1}</span> {label}
            {when !== undefined && <span className="snz-when">{wakeWords(when, now)}</span>}
          </button>
        );
      })}
      <label className="snz-custom">Custom… <input type="datetime-local" id="snzWhen" onChange={(e) => { if (e.target.value) pick({ until: e.target.value }); }} /></label>
      {ask.canUnsnooze && <button onClick={unsnooze}>Unsnooze</button>}
    </div>
  );
}

export function SnoozeMenu({ onSnooze, onUnsnooze }: { onSnooze: (about: RowName[], when: SnoozeWhen, from?: "card") => void; onUnsnooze: () => void }) {
  const ask = snoozeAsk.useValue();
  const close = () => snoozeAsk.set(null);
  if (!ask) return null;
  const pick = (when: SnoozeWhen) => {
    close();
    onSnooze(ask.about, when, ask.from);
  };
  return (
    <Popover className="snooze-menu rac" isOpen triggerRef={{ current: visibleAnchor(ask.anchor) ?? document.body }} placement="bottom start" offset={4} onOpenChange={(open) => { if (!open) close(); }}>
      <Dialog aria-label="Snooze until">
        <Choices ask={ask} pick={pick} unsnooze={() => { close(); onUnsnooze(); }} />
      </Dialog>
    </Popover>
  );
}
