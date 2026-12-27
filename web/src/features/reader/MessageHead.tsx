// A message's head: who it is from, to whom and when, and on a click its headers as they are.
import { useId, useState } from "react";
import { avatarHue, initialsOf } from "../../lib/text";
import { Icon } from "../../lib/ui/Icon";
import { SenderButton } from "../discovery";
import { folderTitle, useFolders, type Mailbox, type Opened, type Row } from "../mailbox";
import { saidWhen, toWhom } from "./words";

export type Body = Extract<Opened, { ok: true }>;

function Envelope({ d, id }: { d: Body; id: string }) {
  const rows = [["From", d.from_addr], ["Reply to", d.reply_to], ["To", d.to], ["Cc", d.cc], ["Date", d.date], ["Account", d.account]] as const;
  return (
    <dl className="rd-env" id={id}>
      {rows.map(([label, value]) => (value ? <div key={label}><dt>{label}</dt><dd>{value}</dd></div> : null))}
    </dl>
  );
}

// Over the subject's foot, what the list says of the message and where it lies when that isn't the Inbox, which goes unsaid.
export function Chips({ d, row }: { d: Body; row: Row | undefined }) {
  const { data } = useFolders(d.account);
  const role = data?.folders.find((f) => f.name === d.folder)?.role;
  const filed = data && role !== "inbox" ? folderTitle(d.folder, data.folders) : "";
  if (!row?.action && !filed) return null;
  return (
    <div className="rd-top">
      {row?.action && <span className="rchip need">Needs you</span>}
      {filed && <span className="rchip"><Icon name="folder" /> {filed}</span>}
    </div>
  );
}

// Whom it is from and to, in a line, and its headers on a click.
export function Addressed({ d, mine }: { d: Body; mine: ReadonlySet<string> }) {
  const [details, setDetails] = useState(false);
  const envelope = useId();
  const address = d.from_addr ?? "", to = toWhom(d.to, mine, Boolean(d.is_draft));
  return (
    <>
      <div className="rd-to">
        <span>{address && address !== d.from_name && <><span className="ad">{address}</span>{to && " · "}</>}{to}</span>
        <button className="rd-details" aria-expanded={details} aria-controls={details ? envelope : undefined} title="Full addresses, date and account" onClick={() => setDetails(!details)}>Details <Icon name="down" /></button>
      </div>
      {details && <Envelope d={d} id={envelope} />}
    </>
  );
}

export function MessageHead({ d, m, mine }: { d: Body; m: Mailbox; mine: ReadonlySet<string> }) {
  const name = d.from_name || d.from_addr || "(unknown sender)", address = d.from_addr ?? "";
  return (
    <div className="rd-from">
      <span className="av" style={{ "--h": avatarHue(address || name) } as React.CSSProperties} aria-hidden="true">{initialsOf(d.from_name, address)}</span>
      <div className="rd-who">
        <div className="rd-by"><SenderButton name={name} addr={address} m={m} /><span className="rd-when" title={d.date}>{saidWhen(d.date)}</span></div>
        <Addressed d={d} mine={mine} />
      </div>
    </div>
  );
}
