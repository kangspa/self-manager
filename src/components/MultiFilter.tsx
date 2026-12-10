import { useState } from "react";
import { OptionItem } from "../lib/hooks";
import { Chip } from "./ui";
import { Icon } from "./Icon";
import caretDownIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_down.svg?raw";

/**
 * A filter button that picks several options of one set at once; none picked = no filter.
 * `value` holds the picked option ids and `onChange` gets the new list (the
 * caller stores it, usually with useIdList). Archived options only show while
 * picked. The pop-up closes when the transparent backdrop behind it is clicked.
 * Used by: features/goals/Goals, features/ledger/Expenses, home widgets (goals, ledger).
 */
export function MultiFilter({ options, value, onChange, label }: { options: OptionItem[]; value: number[]; onChange: (v: number[]) => void; label: string }) {
  const [open, setOpen] = useState(false);
  const picked = options.filter((o) => value.includes(o.id));
  const visible = options.filter((o) => !o.archived || value.includes(o.id));
  const toggle = (id: number) => onChange(value.includes(id) ? value.filter((x) => x !== id) : [...value, id]);
  return (
    <div className="add-menu multi-filter">
      <button className={`btn ${picked.length ? "on" : ""}`} onClick={() => setOpen(!open)}>
        {picked.length === 0 ? `${label} 전체` : picked.length === 1 ? picked[0].label : `${label} ${picked.length}개`}
        <Icon svg={caretDownIcon} size={18} />
      </button>
      {open && (
        <>
          <div className="add-menu-back" onClick={() => setOpen(false)} />
          <div className="add-menu-pop multi-filter-pop">
            {visible.length === 0 && <div className="faint small" style={{ padding: 8 }}>선택값이 없습니다</div>}
            {visible.map((o) => (
              <label key={o.id} className="multi-filter-item">
                <input type="checkbox" checked={value.includes(o.id)} onChange={() => toggle(o.id)} />
                <Chip label={o.label} color={o.color} />
              </label>
            ))}
            {value.length > 0 && <button onClick={() => onChange([])}>모두 해제</button>}
          </div>
        </>
      )}
    </div>
  );
}
