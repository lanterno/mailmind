// What an Undo takes back, as the float offers it and z asks for it: the last thing done.
import { createFloat, OFFERS_MS } from "../../lib/toast";

// What it is called, and the group the core did it under.
interface Offer { label: string; group: string }

export const undoFloat = createFloat(OFFERS_MS);
// What was offered last, though its time may be up: none once it was taken, or a verb was asked since.
let offered: Offer | null = null;

// A toast has just told a screen reader what happened: this adds what can be done about it.
export function offerUndo(label: string, group: string) {
  offered = { label, group };
  undoFloat.show(label, "Undo is available");
}

// What the float offers now, taken down.
export function takeOffer(): Offer | null {
  const now = undoFloat.shown.get(), was = now && !now.over ? offered : null;
  offered = null;
  undoFloat.clear();
  return was;
}

// There is nothing left to undo of `group`: it is offered no more, nor once what is still being answered has been.
export function withdrawOffer(group: string) {
  if (next.offer?.group === group) next = { ...next, offer: null };
  if (offered?.group === group) takeOffer();
}

// The verbs an Undo could take back that are still being answered, how many have been asked, and whether the last of them was
// refused. `next` is what is offered once all have been: the newest done, by its turn, else what stood before the first.
let unanswered = 0, asked = 0, refusedLast = false;
let next: { turn: number; offer: Offer | null } = { turn: 0, offer: null };
const waiting: (() => void)[] = [];

// A verb an Undo could take back is asked, and is the last thing done from then on: what was done before is offered no more,
// but where this comes to nothing. What is called with what takes it back once the core did it, null where nothing can, or
// with "refused".
export function verbAsked(): (came: Offer | null | "refused") => void {
  if (!unanswered++) next = { turn: 0, offer: takeOffer() };
  const turn = ++asked;
  return (came) => {
    if (turn === asked) refusedLast = came === "refused";
    if (came && came !== "refused" && turn > next.turn) next = { turn, offer: came };
    if (--unanswered) return;
    if (next.offer) offerUndo(next.offer.label, next.offer.group);
    for (const go of waiting.splice(0)) go();
  };
}

// Whether the last thing done is still being answered; and, once it has been, whether it was refused: an Undo asked for
// meanwhile then has nothing of it to take back, and takes back nothing done before it.
export const isAnswering = () => unanswered > 0;
export const lastRefused = () => new Promise<void>((go) => waiting.push(go)).then(() => refusedLast);

// What an Undo left, or couldn't try, is offered again, but where something done since is, or may be once it is answered.
export function offerAgain(offer: Offer) {
  if (unanswered) next.offer ??= offer;
  else if (!offered) offerUndo(offer.label, offer.group);
}
