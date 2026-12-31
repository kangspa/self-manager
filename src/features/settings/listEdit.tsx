import { InputHTMLAttributes, useEffect, useRef, useState } from "react";
import { db, Table } from "../../lib/api";
import { useOnce } from "../../lib/hooks";
import { useUnsaved } from "../../lib/unsaved";
import { onEnter } from "../../components/ui";
import { Icon } from "../../components/Icon";
import visibilityIcon from "@material-symbols/svg-400/rounded/visibility.svg?raw";
import visibilityOffIcon from "@material-symbols/svg-400/rounded/visibility_off.svg?raw";
import deleteIcon from "@material-symbols/svg-400/rounded/delete.svg?raw";

/*
 * Editing an ordered list of user items in the settings tabs: add one, move
 * one up or down, rename it, hide or show it, delete it. The same steps and
 * the same row layout for every list: a row is
 *   <div className="edit-row"> [icon / colour] <input className="grow" aria-label=…/>
 *     <div className="edit-tools"> [kind select] <MoveButtons/> <HideButton/> <DeleteButton/> </div></div>
 * (.edit-row in styles.css puts the name on its own line on phones, unless it is .one-line;
 * MoveButtons is in components/ui).
 * Used by: OptionsSection (option values), TemplateSections (daily items),
 * GeneralSection (sidebar menus).
 */

/** `list` with item `i` swapped with its neighbour (`d` = -1 up, +1 down); null when there is no neighbour. */
export function swapped<T>(list: readonly T[], i: number, d: number): T[] | null {
  const j = i + d;
  if (j < 0 || j >= list.length) return null;
  const a = [...list];
  [a[i], a[j]] = [a[j], a[i]];
  return a;
}

/**
 * Saves a list's order: every row's `sort` rewritten as 0, 1, 2... in one write,
 * so the order stays clean even if old sort values clashed. Rows already at
 * their place are left alone.
 */
export async function saveOrder(table: Table, rows: readonly { id: number; sort?: unknown }[]) {
  const ops = rows.map((x, k) => ({ x, k })).filter(({ x, k }) => x.sort !== k).map(({ x, k }) => ({ table, row: { id: x.id, sort: k } }));
  if (ops.length) await db.bulk(ops);
}

/** Moves row `i` of `list` one place (`d`) and saves the order. */
export async function moveRow(table: Table, list: readonly { id: number; sort?: unknown }[], i: number, d: number) {
  const next = swapped(list, i, d);
  if (next) await saveOrder(table, next);
}

/**
 * A text box saved when it loses focus. Until something is typed it shows the
 * stored `value`, so a change from another device appears and is never written
 * back by just passing through. `clean` makes the text to store of what was
 * typed; null = not acceptable, the stored one shows again. After a failed save
 * the text stays, and leaving the box again retries.
 */
export function BlurInput({ value, clean, onSave, ...rest }: { value: string; clean: (typed: string) => string | null; onSave: (v: string) => unknown } & Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "onChange" | "onBlur">) {
  const [typed, setTyped] = useState<string | null>(null);
  // Typed in since it got the focus: a stored value arriving now does not replace the text.
  const editing = useRef(false);
  // The saved text is shown until the row is read again, so the old one does not flash up.
  useEffect(() => {
    if (!editing.current) setTyped(null);
  }, [value]);
  return (
    <input
      {...rest}
      value={typed ?? value}
      onChange={(e) => {
        editing.current = true;
        setTyped(e.target.value);
      }}
      onBlur={() => {
        editing.current = false;
        const v = typed === null ? null : clean(typed);
        if (v === null || v === value) return setTyped(null);
        setTyped(v);
        void onSave(v);
      }}
    />
  );
}

/** The name box of a list row: trimmed, and an emptied one keeps the stored name. */
export function LabelInput({ table, row, label }: { table: Table; row: { id: number; label?: string | null }; label: string }) {
  return <BlurInput className="grow" aria-label={label} value={row.label ?? ""} clean={(s) => s.trim() || null} onSave={(v) => db.upsert(table, { id: row.id, label: v })} />;
}

/**
 * The 숨기기 / 다시 사용 toggle (an eye icon): hides an item from pickers
 * without deleting its records. `label` = the item's name, for a distinct
 * accessible name per row ("영양제 숨기기").
 */
export function HideButton({ table, row, label }: { table: Table; row: { id: number; archived?: number | null; label?: string | null }; label?: string }) {
  const name = label ?? row.label ?? "";
  const hidden = !!row.archived;
  const action = hidden ? "다시 사용" : "숨기기";
  return (
    <button
      type="button"
      className="icon-btn"
      // The name says what a press does ("… 다시 사용"); no aria-pressed on top
      // of it ("다시 사용, pressed" would read as a contradiction), and no
      // accent colour (.icon-btn[aria-pressed]) that would make "hidden" look active.
      aria-label={`${name} ${action}`.trim()}
      title={hidden ? "숨김 상태입니다. 누르면 다시 사용합니다" : "숨기기 (기록은 남기고 고르는 목록에서만 뺍니다)"}
      onClick={() => db.upsert(table, { id: row.id, archived: hidden ? 0 : 1 })}
    >
      <Icon svg={hidden ? visibilityOffIcon : visibilityIcon} size={20} />
    </button>
  );
}

/** The trash icon of a list row (neutral, red when pointed at). `onDelete` asks for confirmation itself. */
export function DeleteButton({ label, onDelete }: { label: string; onDelete: () => void }) {
  return (
    <button type="button" className="icon-btn danger" aria-label={`${label} 삭제`.trim()} title="삭제" onClick={onDelete}>
      <Icon svg={deleteIcon} size={20} />
    </button>
  );
}

/**
 * The "add an item" line above a list: a name box (Enter adds, except the
 * Enter that finishes a Korean syllable) and a primary 추가 button.
 * `onAdd(name)` gets the trimmed, non-empty name; the box clears when it resolves.
 */
export function AddRow({ label, placeholder, onAdd, autoFocus }: { label: string; placeholder?: string; onAdd: (name: string) => Promise<unknown> | void; autoFocus?: boolean }) {
  const [name, setName] = useState("");
  useUnsaved(!!name.trim());
  const add = useOnce(async () => {
    const v = name.trim();
    if (!v) return;
    await onAdd(v);
    setName((x) => (x.trim() === v ? "" : x)); // typed on meanwhile: kept
  });
  return (
    <div className="row nowrap add-row">
      <input className="grow" value={name} aria-label={label} placeholder={placeholder ?? label} autoFocus={autoFocus} onChange={(e) => setName(e.target.value)} onKeyDown={onEnter(add)} />
      <button type="button" className="btn primary" onClick={add} disabled={!name.trim()}>추가</button>
    </div>
  );
}
