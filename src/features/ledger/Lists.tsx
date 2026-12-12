import { type ReactNode, useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import type { Row } from "../../lib/api";
import { useRows, useStats } from "../../lib/hooks";
import { usePref } from "../../lib/uiPrefs";
import { won } from "../../lib/date";
import { liveIds } from "../../lib/filters";
import { MultiFilter } from "../../components/MultiFilter";
import { confirmDialog, Empty, Field, Modal, Seg } from "../../components/ui";
import { Icon } from "../../components/Icon";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import editIcon from "@material-symbols/svg-400/rounded/edit.svg?raw";
import { BasisToggle, useLedgerOptions } from "./ledgerShared";
import { ExpenseTable } from "./ExpenseTable";
import { LIST_CAP } from "./Expenses";
import { DEFAULT_TEMPLATE, ListTemplate, listPath, newTemplateId, ORDERS, PASTS, templateQuery, templateSummary, useTemplates } from "./ledgerTemplates";

/**
 * 가계부 > "리스트" tab (rendered by Ledger.tsx): saved views of the expense
 * list ("templates", ledgerTemplates.ts). The templates sit in a row of
 * sub-tabs under the ledger tabs; the one chosen shows its expenses right away,
 * loaded with its saved range, filters and sort. Nothing is picked on this
 * screen: the pencil next to each template's name opens TemplateEditor
 * (name, range, basis, sort, filters, delete), and "+" adds a template.
 *
 * Address: /ledger/lists/<template id>; a bare /ledger/lists shows the
 * template seen last (synced pref "ledger.lists.last", also set when a
 * template is opened by its address), else the first.
 * A row click calls `onEdit` (Ledger.tsx opens ExpenseEditor).
 */
export default function Lists({ tid, onEdit }: { tid?: string; onEdit: (r: Row) => void }) {
  const nav = useNavigate();
  const [templates, save] = useTemplates();
  const [last, setLast] = usePref("ledger.lists.last");
  const [edit, setEdit] = useState<{ t: ListTemplate; isNew: boolean } | null>(null);
  const cur = templates.find((t) => t.id === tid) ?? templates.find((t) => t.id === last) ?? templates[0];
  // A template opened by its address (a home widget row, a link) counts as
  // seen too, so a later bare /ledger/lists comes back to it.
  useEffect(() => {
    if (tid && cur?.id === tid && tid !== last) setLast(tid);
  }, [tid, cur?.id]);
  /** Shows template `id` (and remembers it for the next visit). */
  const open = (id: string) => {
    if (id !== last) setLast(id);
    nav(listPath(id));
  };
  const add = () => setEdit({ t: { ...DEFAULT_TEMPLATE, id: newTemplateId(), name: "새 템플릿" }, isNew: true });

  return (
    <div>
      {/* Plain buttons (aria-current), not a tablist: each template has its own edit button beside it. */}
      <div className="tabs tpl-tabs" role="group" aria-label="리스트 템플릿">
        {templates.map((t) => {
          const on = t.id === cur?.id;
          return (
            <span key={t.id} className={`tpl-tab ${on ? "on" : ""}`}>
              <button aria-current={on ? "page" : undefined} className={`tab ${on ? "on" : ""}`} onClick={() => open(t.id)}>{t.name}</button>
              <button className="icon-btn" aria-label={`${t.name} 템플릿 편집`} title="템플릿 편집 (이름, 기간, 필터, 정렬, 삭제)" onClick={() => setEdit({ t, isNew: false })}>
                <Icon svg={editIcon} size={18} />
              </button>
            </span>
          );
        })}
        <button className="tab tpl-add" aria-label="템플릿 추가" title="템플릿 추가" onClick={add}><Icon svg={addIcon} size={18} /></button>
      </div>
      {cur ? (
        <TemplateList key={cur.id} t={cur} onEdit={onEdit} />
      ) : (
        <Empty>
          템플릿이 없습니다. <button className="link-btn" onClick={add}>템플릿 추가</button>로 자주 보는 기간·필터·정렬을 저장해 두세요.
        </Empty>
      )}
      {edit && (
        <TemplateEditor
          tpl={edit.t}
          isNew={edit.isNew}
          onClose={() => setEdit(null)}
          onSave={(t) => {
            save(edit.isNew ? [...templates, t] : templates.map((x) => (x.id === t.id ? t : x)));
            setEdit(null);
            if (edit.isNew) open(t.id);
          }}
          onDelete={() => {
            const rest = templates.filter((x) => x.id !== edit.t.id);
            save(rest);
            setEdit(null);
            nav(listPath(rest[0]?.id), { replace: true });
          }}
        />
      )}
    </div>
  );
}

/** The expenses of template `t` with their count and total (over all matched rows, not just the listed ones). */
function TemplateList({ t, onEdit }: { t: ListTemplate; onEdit: (r: Row) => void }) {
  const o = useLedgerOptions();
  const { col, filters, order } = templateQuery(t, o);
  const { rows } = useRows("expenses", { filters, order, limit: LIST_CAP });
  const st = useStats("expenses", { filters }, "amount", col);
  const nFilters = liveIds(t.loc, o.loc).length + liveIds(t.item, o.item).length + liveIds(t.status, o.status).length;
  const count = st?.ok ? st.count : null;
  return (
    <div>
      <div className="row" style={{ marginBottom: 12 }}>
        <span className="muted small">
          {templateSummary(t)}
          {nFilters > 0 && ` · 필터 ${nFilters}개`}
        </span>
        <span className="spacer" />
        <span className="muted">
          {!st ? "합계 계산 중…" : st.ok ? (
            <>
              {st.count.toLocaleString("ko-KR")}건 · <b style={{ color: "var(--text)" }}>{won(st.sum)}</b>
            </>
          ) : (
            <span style={{ color: "var(--danger)" }}>건수·합계를 계산하지 못했습니다</span>
          )}
        </span>
      </div>
      {count !== null && count > rows.length && rows.length > 0 && (
        <div className="notice" style={{ marginBottom: 10 }}>
          목록은 정렬 순서대로 앞의 {rows.length.toLocaleString("ko-KR")}건만 보입니다. 건수와 합계는 전체 {count.toLocaleString("ko-KR")}건 기준입니다.
        </div>
      )}
      {rows.length === 0 ? <Empty>이 템플릿에 맞는 지출이 없습니다</Empty> : <ExpenseTable rows={rows} basis={t.basis} onEdit={onEdit} />}
    </div>
  );
}

/**
 * Add/edit dialog for one template: name, how far back (no upper bound:
 * future-dated expenses always show), the day basis, the sort and the three
 * option filters; 삭제 for an existing one. Written on "저장" only.
 */
function TemplateEditor({ tpl, isNew, onSave, onDelete, onClose }: { tpl: ListTemplate; isNew: boolean; onSave: (t: ListTemplate) => void; onDelete: () => void; onClose: () => void }) {
  const o = useLedgerOptions();
  const [d, setD] = useState(tpl);
  const set = (p: Partial<ListTemplate>) => setD((x) => ({ ...x, ...p }));
  const save = () => onSave({ ...d, name: d.name.trim() || "이름 없는 템플릿" });
  return (
    <Modal
      open
      onClose={onClose}
      title={isNew ? "템플릿 추가" : "템플릿 편집"}
      footer={
        <>
          {!isNew && <button className="btn danger" onClick={async () => (await confirmDialog(`"${tpl.name}" 템플릿을 삭제할까요? (지출은 지워지지 않습니다)`, true)) && onDelete()}>삭제</button>}
          <span className="spacer" />
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={save}>저장</button>
        </>
      }
    >
      <Field label="템플릿 이름">
        <input value={d.name} onChange={(e) => set({ name: e.target.value })} onKeyDown={(e) => e.key === "Enter" && !e.nativeEvent.isComposing && save()} autoFocus placeholder="예: 이번 분기 식비" />
      </Field>
      <Block label="조회 기간" hint="오늘부터 거슬러 올라갈 기간입니다. 오늘 이후 날짜의 지출은 항상 포함됩니다.">
        <Seg buttonType="button" value={d.past} items={PASTS} onChange={(past) => set({ past })} style={{ flexWrap: "wrap" }} />
      </Block>
      <Block label="날짜 기준"><BasisToggle value={d.basis} onChange={(basis) => set({ basis })} withDelivery /></Block>
      <Block label="정렬"><Seg buttonType="button" value={d.order} items={ORDERS} onChange={(order) => set({ order })} /></Block>
      <Block label="필터 (고르지 않으면 전체)">
        <div className="row">
          <MultiFilter label="결제 위치" options={o.loc} value={d.loc} onChange={(loc) => set({ loc })} />
          <MultiFilter label="품목" options={o.item} value={d.item} onChange={(item) => set({ item })} />
          <MultiFilter label="상태" options={o.status} value={d.status} onChange={(status) => set({ status })} />
        </div>
      </Block>
    </Modal>
  );
}

/** Like Field, but not a <label>: it holds buttons (a label would press the first one when its text is clicked). */
function Block({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <div className="field">
      <span className="field-label">{label}</span>
      {children}
      {hint && <span className="field-hint">{hint}</span>}
    </div>
  );
}
