// The reply under a message: closed, a line to start one from, the reply written ahead when there is one, Forward and the quick replies;
// open, the reply being written, which the composer draws in the place kept here.
import type { Copy } from "../../lib/copy";
import { avatarHue, initialsOf } from "../../lib/text";
import { Icon } from "../../lib/ui/Icon";
import { answer, composerAt, composing, QUICK, useDraftChip, useReplyPlace } from "../compose";

// `keys`: the messages a reply written here may answer, a conversation's all. `me`: the account that answers, by name.
export function ReplyBox({ to, keys, line, me, account, ai, quick }: { to: Copy; keys: number[]; line: string; me: string; account: string; ai: boolean; quick: boolean }) {
  const place = useReplyPlace(keys);
  const open = composerAt.useValue()?.here ?? false;
  const written = useDraftChip(to.key);
  return (
    <div className={open ? "ireply open" : "ireply"}>
      {!open && (
        <>
          <div className="ireply-row">
            <button className="ireply-line" title="Write a reply here (r)" onClick={() => void answer(to, ai)}>
              <span className="av" style={{ "--h": avatarHue(account) } as React.CSSProperties} aria-hidden="true">{initialsOf(me, account)}</span>
              <span className="ireply-say">{line}</span><kbd aria-hidden="true">r</kbd>
            </button>
            {ai && written === "ready" && <button className="cab cab-draft" title="The reply AI wrote ahead, to read and change before you send it" onClick={() => void answer(to, ai)}><Icon name="wind" /> Use the drafted reply</button>}
            <button className="cab" title="Forward (f)" onClick={() => void composing.forward(to)}><Icon name="forward" /> Forward</button>
          </div>
          {quick && (
            <div className="qr-row" role="group" aria-label="Quick replies">
              {QUICK.map((q) => <button key={q.key} className="qr" data-qr={q.key} onClick={() => void composing.quickReply(to, q.key)}>{q.chip}</button>)}
            </div>
          )}
        </>
      )}
      <div ref={place} />
    </div>
  );
}
