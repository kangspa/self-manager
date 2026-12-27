import { useState } from "react";
import { db } from "../../lib/api";
import { OptionItem, useOptionSet } from "../../lib/hooks";
import { isAndroid } from "../../lib/platform";
import { confirmDialog, Empty, Fold, Modal, MoveButtons } from "../../components/ui";
import { ColorField } from "../../components/ColorField";
import { nthColor, usePalette } from "../../lib/colors";
import { AddRow, DeleteButton, HideButton, moveRow, saveLabel } from "./listEdit";
import { Icon } from "../../components/Icon";
import tuneIcon from "@material-symbols/svg-400/rounded/tune.svg?raw";

// User-editable choice lists ("option sets") such as the ledger's payment
// places or the goals' categories. Each value is a row of `option_items`
// (set_key, label, color, sort, archived), read with useOptionSet (lib/hooks).
// Three ways in, all sharing OptionSetBody:
//   - OptionsSection: the 선택값 관리 settings tab (every set).
//   - OptionSetsButton: "선택값" (tune icon) in a page header (that page's sets).
//   - OptionManager: one set in a dialog, opened from OptionSelect in components/ui.

/** [set_key, title, hint] of every option set; set_key's prefix ("expense.") names the page. */
export const OPTION_SETS: [string, string, string][] = [
  ["expense.location", "가계부 · 결제 위치", "휴대폰의 알림 가계부에서 앱을 고르면 앱 이름으로 자동 추가됩니다"],
  ["expense.item", "가계부 · 품목", ""],
  ["expense.status", "가계부 · 현재 상태", "맨 위 항목이 새 지출의 기본 상태입니다"],
  ["goal.status", "목표 · 상태", "맨 위 항목이 새 목표의 기본 상태입니다. 처음 순서(예정, 진행)에서는 목표 화면에 '진행'이 먼저 보입니다"],
  ["goal.category", "목표 · 카테고리", ""],
];

/**
 * One value: color, label (saved when the box loses focus), move up/down,
 * hide/show, delete. `list`/`i` are the whole set and this value's place in it.
 */
function OptionRow({ o, list, i }: { o: OptionItem; list: OptionItem[]; i: number }) {
  const [label, setLabel] = useState(o.label);
  // Swap with the neighbour and save the whole order (see listEdit).
  const move = (dir: -1 | 1) => moveRow("option_items", list, i, dir);
  return (
    // .edit-row: on a phone the name gets the first line (beside its dot), the buttons go below.
    <div className="list-row edit-row" style={{ opacity: o.archived ? 0.5 : 1 }}>
      {/* One dot per row; a press opens the palette and the full picker. */}
      <ColorField compact label={`${o.label} 색 바꾸기`} value={o.color ?? "#9b9b9b"} onChange={(c) => c && db.upsert("option_items", { id: o.id, color: c })} />
      <input className="grow" value={label} aria-label="값 이름" onChange={(e) => setLabel(e.target.value)} onBlur={() => saveLabel("option_items", o, label)} />
      <div className="edit-tools">
        <MoveButtons index={i} count={list.length} label={o.label} onMove={move} />
        <HideButton table="option_items" row={o} />
        <DeleteButton label={o.label} onDelete={async () => (await confirmDialog(`'${o.label}'을(를) 삭제할까요?\n이미 이 값을 쓰는 항목은 '선택 안 함'으로 보입니다. 기록을 유지하려면 '숨기기'를 쓰세요.`, true)) && db.remove("option_items", o.id)} />
      </div>
    </div>
  );
}

/**
 * The editor of one set: its values (OptionRow each) and a "new value" box (Enter adds, except mid-IME).
 * `list` comes from the caller, `ready` = it is loaded ("no values yet" shows only then).
 */
function OptionSetBody({ setKey, hint, list, ready, autoFocus }: { setKey: string; hint: string; list: OptionItem[]; ready: boolean; autoFocus?: boolean }) {
  const [palette] = usePalette();
  const add = (label: string) => db.upsert("option_items", { set_key: setKey, label, color: nthColor(palette, list.length), sort: list.length });
  return (
    <>
      {hint && <div className="faint small" style={{ marginBottom: 8 }}>{hint}</div>}
      {/* Added above the list, as in 일일 관리 항목. */}
      <AddRow label="새 값" placeholder="새 값 이름" onAdd={add} autoFocus={autoFocus} />
      {list.length === 0 ? ready && <Empty>아직 값이 없습니다</Empty> : <div className="list" style={{ marginTop: 10 }}>{list.map((o, i) => <OptionRow key={o.id} o={o} list={list} i={i} />)}</div>}
    </>
  );
}

/** One set as a foldable card (title + count of values in use). */
function OptionSet({ setKey, title, hint }: { setKey: string; title: string; hint: string }) {
  const { rows: list, ready } = useOptionSet(setKey);
  return (
    <Fold head={<><b>{title}</b> <span className="faint small">{ready && `${list.filter((o) => !o.archived).length}개`}</span></>}>
      <OptionSetBody setKey={setKey} hint={hint} list={list} ready={ready} />
    </Fold>
  );
}

/**
 * One option set edited in place, from the page that uses it (no trip to 설정).
 * Used by: components/ui OptionSelect (lazy-loaded; opened by the select's last, "manage" entry).
 */
export function OptionManager({ setKey, onClose }: { setKey: string; onClose: () => void }) {
  const [, title, hint] = OPTION_SETS.find(([k]) => k === setKey) ?? [setKey, "선택값", ""];
  const { rows: list, ready } = useOptionSet(setKey);
  return (
    <Modal open steady onClose={onClose} title={`${title} 관리`} footer={<button className="btn primary" onClick={onClose}>완료</button>}>
      {/* No focus on the phone: its keyboard would come up over the dialog that just opened. */}
      <OptionSetBody setKey={setKey} hint={hint} list={list} ready={ready} autoFocus={!isAndroid} />
    </Modal>
  );
}

/**
 * A page's option sets (e.g. 가계부: 결제 위치·품목·현재 상태), from its header.
 * `prefix` picks the sets ("expense.", "goal.").
 * Used by: features/ledger/Ledger, features/goals/Goals.
 */
export function OptionSetsButton({ prefix }: { prefix: string }) {
  const [open, setOpen] = useState(false);
  const sets = OPTION_SETS.filter(([k]) => k.startsWith(prefix));
  return (
    <>
      <button className="btn" onClick={() => setOpen(true)} aria-label="선택값" title="이 화면에서 고르는 값을 추가·수정합니다"><Icon svg={tuneIcon} /> <span className="btn-label">선택값</span></button>
      {open && (
        <Modal open wide steady onClose={() => setOpen(false)} title="선택값 관리" footer={<button className="btn primary" onClick={() => setOpen(false)}>완료</button>}>
          <div className="stack">{sets.map(([k, t, h]) => <OptionSet key={k} setKey={k} title={t} hint={h} />)}</div>
        </Modal>
      )}
    </>
  );
}

/** The 선택값 관리 settings tab: every option set. Shown by: Settings. */
export default function OptionsSection() {
  return (
    <div>
      <p className="tab-intro">가계부와 목표에서 고르는 선택형 값을 직접 구성합니다.</p>
      <div className="stack">{OPTION_SETS.map(([k, t, h]) => <OptionSet key={k} setKey={k} title={t} hint={h} />)}</div>
    </div>
  );
}
