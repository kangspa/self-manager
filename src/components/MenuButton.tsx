import { KeyboardEvent, ReactNode, useEffect, useRef, useState } from "react";
import { Icon } from "./Icon";
import { useEscLayer } from "./ui";

/**
 * A button that opens a small list of actions under it (a transparent backdrop
 * closes it on an outside click). The list opens upwards when there is no room
 * under the button: opened below the window's edge, focusing its first choice
 * would scroll the page.
 * `name`: the button's accessible name and tooltip, for one that shows only an icon on a phone.
 * Used by: features/home (header), features/work/WorkItem (AddMenu).
 */
export type MenuAction = { icon: string; label: string; onPick: () => void };
export function MenuButton({ label, name, items, className }: { label: ReactNode; name?: string; items: MenuAction[]; className: string }) {
  const [open, setOpen] = useState(false);
  const [up, setUp] = useState(false);
  const btn = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLSpanElement>(null);
  // Close and give focus back to the button (Esc, outside click).
  const close = () => {
    setOpen(false);
    btn.current?.focus({ preventScroll: true });
  };
  const toggle = () => {
    const r = btn.current?.getBoundingClientRect();
    if (r) {
      const need = items.length * 42 + 16; // about the list's height with its gap
      // In a page the room ends where it scrolls (a phone's menu bar stands below it).
      const floor = btn.current?.closest(".content")?.getBoundingClientRect().bottom ?? window.innerHeight;
      setUp(floor - r.bottom < need && r.top > need);
    }
    setOpen(!open);
  };
  // Esc closes only this list, not a dialog underneath it.
  useEscLayer(open, close);
  // Focus the first choice when the list opens, so arrows / Tab start there.
  useEffect(() => {
    if (open) pop.current?.querySelector("button")?.focus({ preventScroll: true });
  }, [open]);
  // ↑ / ↓ move between the choices.
  const arrows = (e: KeyboardEvent<HTMLSpanElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const all = [...(pop.current?.querySelectorAll("button") ?? [])];
    const i = all.indexOf(document.activeElement as HTMLButtonElement);
    all[(i + (e.key === "ArrowDown" ? 1 : all.length - 1)) % all.length]?.focus();
  };
  return (
    <span className="add-menu">
      <button ref={btn} className={className} onClick={toggle} aria-expanded={open} aria-haspopup="true" aria-label={name} title={name}>{label}</button>
      {open && (
        <>
          <span className="add-menu-back" onClick={close} />
          <span className={`add-menu-pop ${up ? "up" : ""}`} ref={pop} onKeyDown={arrows}>
            {items.map((a) => (
              <button key={a.label} onClick={() => { close(); a.onPick(); }}><Icon svg={a.icon} /> {a.label}</button>
            ))}
          </span>
        </>
      )}
    </span>
  );
}
