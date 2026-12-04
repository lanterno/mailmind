// The senders whose remote images always show, as the server keeps them, each with a way to let it go: a message held its only
// way in or out before. Saying one always shows is the reader's (“Always for this sender”).
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError } from "../../lib/api/client";
import { imageSendersQuery, setImageSender } from "../../lib/imageSenders";
import { toast } from "../../lib/toast";

export function ImageSendersForm() {
  const qc = useQueryClient();
  const { data, isError } = useQuery(imageSendersQuery);
  const letGo = (address: string) => {
    setImageSender(qc, address, false)
      .then(() => toast(`Images from ${address} wait to be asked for again`))
      .catch((e: unknown) => toast(e instanceof ApiError && e.detail ? `Couldn’t remove: ${e.detail}` : "Couldn’t remove"));
  };
  const senders = data?.senders ?? [];
  return (
    <div className="set-form" id="imageSenders">
      <div className="lbl">Remote images</div>
      {isError && <div className="set-help">Couldn’t read the senders whose images always show.</div>}
      {data && senders.length === 0 && <div className="set-help">No sender’s images always show. In a message, “Always for this sender” shows them from then on.</div>}
      {senders.length > 0 && (
        <>
          <ul className="img-senders" aria-label="Senders whose images always show">
            {senders.map((address) => (
              <li key={address} className="pref-line" data-sender={address}>
                <span className="pref-name img-sender">{address}</span>
                <button className="set-mini" aria-label={`Stop always showing images from ${address}`} onClick={() => letGo(address)}>Remove</button>
              </li>
            ))}
          </ul>
          <div className="set-help">Their images load as each message opens. Removed, a sender’s wait until you ask, one message at a time.</div>
        </>
      )}
    </div>
  );
}
