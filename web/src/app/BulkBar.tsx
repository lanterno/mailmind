// The bar over the list while rows are marked: how many, what is done with them most, the rest under ⋯, and a way out.
import { Button, Menu, MenuItem, MenuTrigger, Popover } from "react-aria-components";
import { snoozeAsk } from "../features/attention";
import type { Mailbox } from "../features/mailbox";
import { clearMarks, type BulkVerb } from "../features/mailbox/actions";
import { entries } from "../lib/entries";
import { Icon } from "../lib/ui/Icon";

type Rarer = Exclude<BulkVerb, "archive" | "trash">;
const RARER = entries<Rarer, [icon: string, name: string]>({
  read: ["eye", "Mark read"], unread: ["mail", "Mark unread"], star: ["star", "Star"], mute: ["bell-off", "Mute"], junk: ["ban", "Junk"],
});

export function BulkBar({ m }: { m: Mailbox }) {
  const n = m.marks.size;
  if (!n) return null;
  const snooze = (anchor: Element) => snoozeAsk.set({ about: m.markedRows.map(m.nameOf), anchor, canUnsnooze: false });
  return (
    <div className="bulkbar" id="bulkbar" role="toolbar" aria-label="Marked messages">
      <span className="bcount">{n} selected</span>
      <button className="bb" title="Archive (e)" onClick={() => m.bulk("archive")}><Icon name="archive" /> Archive</button>
      <button className="bb bb-del" title="Delete (d)" onClick={() => m.bulk("trash")}><Icon name="trash" /> Delete</button>
      <button className="bb" title="Snooze (h)" onClick={(e) => snooze(e.currentTarget)}><Icon name="clock" /> Snooze</button>
      <button className="bb" id="bbMove" title="Move to a folder (m)" onClick={m.askMove}><Icon name="folder" /> Move</button>
      <MenuTrigger>
        <Button className="bb bb-more" aria-label="More for the marked messages"><Icon name="more" /></Button>
        <Popover className="snooze-menu rac" placement="bottom end" offset={4}>
          <Menu onAction={(verb) => m.bulk(verb as Rarer)}>
            {RARER.map(([verb, [icon, name]]) => <MenuItem key={verb} id={verb} className="am-item" textValue={name}><Icon name={icon} /> {name}</MenuItem>)}
          </Menu>
        </Popover>
      </MenuTrigger>
      <button className="bb bclear" aria-label="Clear the marks" title="Clear the marks (Esc)" onClick={clearMarks}>×</button>
    </div>
  );
}
