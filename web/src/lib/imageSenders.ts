// The senders whose remote images always show, once a person has said so (`/api/sender/images`). The server keeps them, lists
// them for Settings, and says of each message it opens whether its sender is one (`images_allowed`). What a person says in this
// page is kept here beside that, since a body opened before they said it carries the older answer. The reader says it of one
// sender and Settings lets one go, so both read it from here.
import type { QueryClient } from "@tanstack/react-query";
import { get, post } from "./api/client";
import { createStore } from "./store";

export type Said = ReadonlyMap<string, boolean>;

// What was said in this page of each sender, by its address as the server keeps it.
export const imageSendersSaid = createStore<Said>(new Map());

// The list Settings shows.
export const imageSendersQuery = { queryKey: ["imageSenders"], queryFn: () => get("/api/sender/images") } as const;

// An address as the server compares a message's sender with those kept (trimmed, in lowercase), or null for none.
export function senderKey(address: string | null | undefined): string | null {
  const key = (address ?? "").trim().toLowerCase();
  return key.includes("@") ? key : null;
}

// Whether the images of mail from `fromAddr` always show: what was said in this page, else what the server said as it opened the
// message. One with no sender never does.
export function alwaysShows(said: Said, fromAddr: string | null | undefined, imagesAllowed: boolean): boolean {
  const key = senderKey(fromAddr);
  return key !== null && (said.get(key) ?? imagesAllowed);
}

// `said` with what the server answered of one sender, and of the address as it was asked, which a message's sender may write
// in other capitals.
export function withSaid(said: Said, answered: { address: string; allow: boolean }, asked: string): Said {
  const next = new Map(said);
  next.set(answered.address, answered.allow);
  const key = senderKey(asked);
  if (key !== null) next.set(key, answered.allow);
  return next;
}

// Have the server keep `address` (or let it go), hold its answer for the messages already open, and read the list again.
export async function setImageSender(qc: QueryClient, address: string, allow: boolean) {
  const answered = await post("/api/sender/images", { address, allow });
  imageSendersSaid.set(withSaid(imageSendersSaid.get(), answered, address));
  void qc.invalidateQueries({ queryKey: imageSendersQuery.queryKey });
  return answered;
}
