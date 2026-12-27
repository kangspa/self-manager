import { ReactNode, useState } from "react";
import { Modal } from "./ui";
import { useUnsaved } from "../lib/unsaved";
import { ColorPicker } from "./ColorPicker";
import { isHex, usePalette } from "../lib/colors";

/*
 * Choosing a colour, the same way everywhere: the palette's dots (lib/colors,
 * editable in 설정 › 일반) plus "다른 색", which opens the full picker
 * (components/ColorPicker) in a dialog.
 * Used by: features (calendar, memos, work/ProjectModal, settings: options,
 * daily items, the palette itself), components/RichEditor (custom text colour).
 */

/**
 * The picker in a dialog. The colour changes only on 적용 (apply); 취소 or Esc
 * leave it as it was. `palette` dots on top set the draft. `extra` = more
 * footer buttons on the left (e.g. 색 없음, 삭제).
 */
export function ColorDialog({ title = "색 선택", value, onApply, onClose, palette, extra }: { title?: string; value: string | null; onApply: (hex: string) => void; onClose: () => void; palette?: string[]; extra?: ReactNode }) {
  const [draft, setDraft] = useState(isHex(value) ? value.toLowerCase() : palette?.[0] ?? "#4b8bf5");
  const [first] = useState(draft);
  useUnsaved(draft !== first);
  return (
    <Modal
      open
      onClose={onClose}
      title={title}
      footer={
        <>
          {extra}
          <span className="grow" />
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={() => { onApply(draft); onClose(); }}>적용</button>
        </>
      }
    >
      {palette && (
        <div className="colors wrap" style={{ marginBottom: 12 }}>
          {palette.map((c) => <Dot key={c} color={c} on={draft === c} onClick={() => setDraft(c)} />)}
        </div>
      )}
      <ColorPicker value={draft} onChange={setDraft} />
    </Modal>
  );
}

// One round colour button. `color` "" = paint it with `fill` (the "no colour" look).
// `opener`: the dot only opens the picker (no chosen / not chosen state to announce).
function Dot({ color, on, onClick, fill, title, opener }: { color: string; on: boolean; onClick: () => void; fill?: string; title?: string; opener?: boolean }) {
  return <button type="button" title={title ?? color} aria-label={title ?? color} aria-pressed={opener ? undefined : on} className={`color-dot ${on ? "on" : ""}`} style={{ background: color || fill }} onClick={onClick} />;
}

/**
 * A colour input. `value` "#rrggbb" or null (no colour).
 * `none`: a CSS colour; when given, a first dot means "no colour" and shows
 * what the item looks like without one (e.g. "var(--accent)").
 * `compact`: one dot with the colour; a press opens the dialog (palette +
 * picker), for lists with a colour on every row. `label`: the compact dot's
 * name (default "색 바꾸기"; e.g. "카드 색 바꾸기" so each row's dot is distinct).
 */
export function ColorField({ value, onChange, none, compact, label }: { value: string | null | undefined; onChange: (hex: string | null) => void; none?: string; compact?: boolean; label?: string }) {
  const [palette] = usePalette();
  const [open, setOpen] = useState(false);
  const cur = isHex(value) ? value.toLowerCase() : null;
  const dialog = open && (
    <ColorDialog
      value={cur}
      palette={compact ? palette : undefined}
      onApply={onChange}
      onClose={() => setOpen(false)}
      extra={compact && none !== undefined && <button className="btn" onClick={() => { onChange(null); setOpen(false); }}>색 없음</button>}
    />
  );
  if (compact) {
    return (
      <>
        <Dot color={cur ?? ""} fill={none ?? "var(--bg-hover)"} on={false} opener title={label ?? "색 바꾸기"} onClick={() => setOpen(true)} />
        {dialog}
      </>
    );
  }
  // A colour chosen with the picker (not in the palette) shows inside the "다른 색" button:
  // a dot of its own would push that button along the row.
  const custom = cur && !palette.includes(cur) ? cur : null;
  return (
    <div className="colors wrap">
      {none !== undefined && <Dot color="" fill={none} on={!cur} title="색 없음" onClick={() => onChange(null)} />}
      {palette.map((c) => <Dot key={c} color={c} on={cur === c} onClick={() => onChange(c)} />)}
      <button type="button" className={`color-more ${custom ? "on" : ""}`} onClick={() => setOpen(true)} title={custom ? `지금 색: ${custom}` : "팔레트에 없는 색을 고릅니다"}>
        <span className="color-more-dot" style={custom ? { background: custom } : undefined} />다른 색
      </button>
      {dialog}
    </div>
  );
}
