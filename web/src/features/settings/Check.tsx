// One setting that is on or off: its words, and a switch at the line's end.
export function Check({ checked, onChange, children }: { checked: boolean; onChange: (on: boolean) => void; children: React.ReactNode }) {
  return <label className="pref-line pref-check"><span className="pref-name">{children}</span><input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} /></label>;
}
