import { useRef, useState } from "react";
import { isAndroid } from "../../lib/platform";
import { Modal } from "../../components/ui";
import { Icon } from "../../components/Icon";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import removeIcon from "@material-symbols/svg-400/rounded/remove.svg?raw";
import { Cfg, WidgetDef } from "./widgets";
import { Layout, MAX_CELLS, minGrid, Widget } from "./layout";
import { WidgetIcon } from "./WidgetFrame";

/**
 * The two dialogs of the home screen: a widget's settings (설정값 변경) and the
 * grid size (격자). Both edit a local copy and hand it back only on "저장".
 *
 * Used by: features/home/Home.tsx.
 */

/**
 * Settings dialog of one widget. It shows the widget kind's own `Config`
 * component with a draft of `w.cfg`; `onSave(cfg)` gets the whole new settings.
 */
export function ConfigModal({ w, def, onSave, onClose }: { w: Widget; def: WidgetDef; onSave: (cfg: Cfg) => void; onClose: () => void }) {
  const [draft, setDraftState] = useState<Cfg>(w.cfg);
  // Saved from the ref: a pick made right before "저장" is never lost to a render not yet done.
  const cur = useRef(draft);
  // Config components pass only the keys they change; they are merged in.
  const setDraft = (p: Cfg) => {
    cur.current = { ...cur.current, ...p };
    setDraftState(cur.current);
  };
  const C = def.Config!;
  return (
    <Modal
      open
      form
      onClose={onClose}
      title={
        <span className="row nowrap" style={{ gap: 6 }}>
          <WidgetIcon def={def} />
          {def.label} 설정
        </span>
      }
      footer={
        <>
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={() => { onSave(cur.current); onClose(); }}>저장</button>
        </>
      }
    >
      <C cfg={draft} set={setDraft} />
    </Modal>
  );
}

/**
 * Grid size dialog: columns and rows, each between what the placed widgets
 * need (minGrid) and MAX_CELLS. "기본 배치로" calls `onReset` (Home asks first).
 */
export function GridModal({ layout, onSave, onReset, onClose }: { layout: Layout; onSave: (cols: number, rows: number) => void; onReset: () => void; onClose: () => void }) {
  const [cols, setCols] = useState(layout.cols);
  const [rows, setRows] = useState(layout.rows);
  const min = minGrid(layout);
  // One "label  −  n  +" row (remove / add icons as the − and + buttons).
  const Step = ({ label, v, set, lo }: { label: string; v: number; set: (n: number) => void; lo: number }) => (
    <div className="row">
      <span style={{ width: 92 }}>{label}</span>
      <button className="btn sm" disabled={v <= lo} onClick={() => set(v - 1)} aria-label={`${label} 줄이기`} title="줄이기"><Icon svg={removeIcon} size={18} /></button>
      <b className="tabnum" style={{ width: 28, textAlign: "center" }}>{v}</b>
      <button className="btn sm" disabled={v >= MAX_CELLS} onClick={() => set(v + 1)} aria-label={`${label} 늘리기`} title="늘리기"><Icon svg={addIcon} size={18} /></button>
    </div>
  );
  return (
    <Modal
      open
      form
      onClose={onClose}
      title="홈 격자"
      footer={
        <>
          <button className="btn ghost" onClick={onReset}>기본 배치로</button>
          <span className="spacer" />
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={() => { onSave(cols, rows); onClose(); }}>저장</button>
        </>
      }
    >
      <div className="stack">
        <div className="faint small">홈 화면을 가로 × 세로 칸으로 나누고, 위젯은 이 칸에 맞춰 놓입니다. 칸은 화면에 보이지 않습니다.</div>
        <Step label="가로 칸 (열)" v={cols} set={setCols} lo={min.cols} />
        <Step label="세로 칸 (행)" v={rows} set={setRows} lo={min.rows} />
        {(min.cols > 1 || min.rows > 1) && <div className="faint small">놓인 위젯보다 작게는 줄일 수 없습니다 (지금 최소 가로 {min.cols} · 세로 {min.rows}). 먼저 위젯을 옮기거나 줄이세요.</div>}
        <div className="faint small">{isAndroid ? "이 홈 화면은 같은 프로필의 휴대폰끼리만 동기화되고, PC 홈 화면과는 따로입니다." : "이 홈 화면은 같은 프로필의 PC(설치형·무설치)끼리만 동기화되고, 휴대폰 홈 화면과는 따로입니다."}</div>
      </div>
    </Modal>
  );
}
