import { useState } from "react";
import { db, Row } from "../../lib/api";
import { useOnce } from "../../lib/hooks";
import { changedOnly } from "../../lib/json";
import { confirmDialog, Field, Modal } from "../../components/ui";
import { RichText } from "../../components/RichText";
import { ColorField } from "../../components/ColorField";
import { STATUSES } from "./WorkItem";

// The dialog that creates or edits a project (name, overall dates, status,
// description, color, archived). Opened by: ByProject ("새 프로젝트" in the header and "설정").

/**
 * Project create/edit dialog. `p` is the project (or `{}` for a new one); edits
 * go to a local copy `d` and are written only on 저장 (save), unlike most of the
 * app which autosaves. Deleting a project keeps its items and AI notes, only
 * unlinking them (done by `delete` in src-tauri/src/db.rs). The timestamp
 * columns are dropped before saving; the database sets them itself. An existing
 * project gets only the fields changed here (see changedOnly).
 */
export function ProjectModal({ p, onClose }: { p: Partial<Row>; onClose: () => void }) {
  const [d, setD] = useState<Partial<Row>>({ ...p });
  const save = useOnce(async () => {
    const { id, created_at, updated_at, ...rest } = d;
    const next = { ...rest, name: (rest.name ?? "").trim() || "새 프로젝트" };
    const cols = p.id ? changedOnly(p, next) : next;
    if (Object.keys(cols).length) await db.upsert("projects", p.id ? { id: p.id, ...cols } : cols);
    onClose();
  });
  return (
    // steady: the description grows while typing, which would lift a phone's bottom sheet.
    <Modal open form steady onClose={onClose} title={p.id ? "프로젝트 설정" : "새 프로젝트"} footer={
      <>
        {p.id && <button className="btn danger" onClick={async () => { if (await confirmDialog("프로젝트를 삭제할까요? 안의 업무와 AI 노트는 남고 프로젝트 연결만 해제됩니다.", true)) { await db.remove("projects", p.id!); onClose(); } }}>삭제</button>}
        <span className="spacer" />
        <button className="btn" onClick={onClose}>취소</button>
        <button className="btn primary" onClick={save}>저장</button>
      </>
    }>
      {/* An existing project opens without a phone's keyboard. */}
      <Field label="이름"><input value={d.name ?? ""} onChange={(e) => setD({ ...d, name: e.target.value })} autoFocus={!p.id || matchMedia("(pointer: fine)").matches} /></Field>
      <div className="grid2" style={{ gap: "0 12px" }}>
        <Field label="전체 일정 시작"><input type="date" value={d.start_date ?? ""} onChange={(e) => setD({ ...d, start_date: e.target.value || null })} /></Field>
        <Field label="전체 일정 종료"><input type="date" value={d.end_date ?? ""} min={d.start_date ?? undefined} onChange={(e) => setD({ ...d, end_date: e.target.value || null })} /></Field>
      </div>
      <Field label="상태">
        <select value={d.status ?? ""} onChange={(e) => setD({ ...d, status: e.target.value || null })}>
          <option value="">지정 안 함</option>
          {STATUSES.map((s) => <option key={s} value={s}>{s}</option>)}
        </select>
      </Field>
      <Field label="설명"><RichText value={d.description ?? ""} onChange={(v) => setD({ ...d, description: v })} owner={p.id ? { table: "projects", id: p.id } : undefined} /></Field>
      {/* Not a <Field> (a <label>): a press on its caption would press the first colour. */}
      <div className="field">
        <span className="field-label">색</span>
        <ColorField value={d.color} onChange={(c) => setD({ ...d, color: c })} none="var(--bg-hover)" />
      </div>
      <label className="row"><input type="checkbox" checked={!!d.archived} onChange={(e) => setD({ ...d, archived: e.target.checked ? 1 : 0 })} /> 보관 (목록에서 숨김)</label>
    </Modal>
  );
}
