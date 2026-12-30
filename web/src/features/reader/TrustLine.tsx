// The line under a message's head, drawn by the page, where the mail can neither forge it nor hide it: where the mail is from, and what
// its frame keeps out, its remote images a click away, for this message or for every one from its sender.
import { useQueryClient } from "@tanstack/react-query";
import { ApiError } from "../../lib/api/client";
import { setImageSender } from "../../lib/imageSenders";
import { toast } from "../../lib/toast";
import { Icon } from "../../lib/ui/Icon";
import type { Body } from "./MessageHead";
import { originOf } from "./words";

// `remote`: how many remote images it has. `sender` is null where there is none to say it of: your own mail, a draft.
export function TrustLine({ d, remote, shown, always, sender, load }: { d: Body; remote: number; shown: boolean; always: boolean; sender: string | null; load: (() => void) | null }) {
  const qc = useQueryClient();
  const origin = originOf(d.from_addr, sender === null ? null : d.sender, d.own_domain);
  const say = (allow: boolean) => {
    if (sender === null) return;
    setImageSender(qc, sender, allow).catch((e: unknown) => toast(e instanceof ApiError && e.detail ? `Couldn’t keep that: ${e.detail}` : "Couldn’t keep that"));
  };
  const images = remote <= 0 ? "none" : always ? "always" : shown ? "shown" : "held";
  return (
    <div className="rd-extbar">
      <span className="ext" data-own={d.own_domain ?? undefined}>
        <Icon name={d.own_domain === "unconfirmed" ? "alert" : "shield"} />{" "}
        {!origin ? "No sender" : <>{origin.place && sender !== null && `${origin.place} · `}<b>{origin.domain}</b>{origin.known && ` · ${origin.known}`}</>}
      </span>
      <span className="rd-imgbar" data-images={images}>
        {images === "none" && "Sandboxed"}
        {images === "held" && `Sandboxed · ${remote} tracker${remote > 1 ? "s" : ""} blocked`}
        {images === "shown" && "Sandboxed · images shown"}
        {images === "always" && "Sandboxed · this sender’s images always show"}
        {images === "held" && load && <button title="Loading a remote image can let the sender know you opened this email" onClick={load}>Show images</button>}
        {(images === "held" || images === "shown") && load && sender !== null && <button title={`Show images in every message from ${sender}, now and from now on`} onClick={() => say(true)}>Always for this sender</button>}
        {images === "always" && sender !== null && <button title="Hold this sender’s images back again until you ask for them" onClick={() => say(false)}>Stop</button>}
      </span>
    </div>
  );
}
