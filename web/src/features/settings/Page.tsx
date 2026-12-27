// A place in Settings: its name, a line on what is set there and where that is kept, and its cards.
import type { ReactNode } from "react";

export function Page({ id, name, lede, kept, children }: { id: string; name: string; lede: string; kept: string; children: ReactNode }) {
  return (
    <div className="set-body" id={id}>
      <h4 className="set-name">{name}</h4>
      <p className="set-lede">{lede} <span id="setSub">{kept}</span></p>
      {children}
    </div>
  );
}
