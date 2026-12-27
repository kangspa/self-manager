import { useState } from "react";
import { db, Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";
import { Empty, Field, Modal, OptionSelect, toast } from "../../components/ui";
import { Icon } from "../../components/Icon";
import closeIcon from "@material-symbols/svg-400/rounded/close.svg?raw";
import linkIcon from "@material-symbols/svg-400/rounded/link.svg?raw";
import { useLedgerOptions } from "./ledgerShared";
import { NotifRule, ruleOf, startValues } from "./notifRule";
import { BANK_PRESETS } from "./bankPresets";

/*
 * 규칙 연결 (rule links): for each app whose notifications are read, which
 * 설정값 (결제 위치 · 품목 · 현재 상태) an expense from it starts with. How
 * alerts are read is not set here: built-in rules read them (only alerts
 * that start with "출금"; KB스타뱅킹 · 우리WON뱅킹 · 카카오뱅크 have their own,
 * described in bankPresets; see src-tauri/src/notif.rs `read`).
 * Works on the PC too: it edits the synced notif_apps rows.
 * Used by: features/ledger/Ledger (the "규칙 연결" header button),
 * features/settings/NotifSection (the 알림 가계부 settings tab).
 */

/** What the dialogs say about how alerts are read: the default rule, for apps without their own. */
export const READ_RULE = "제목이나 내용이 '출금'으로 시작하는 알림만 확인 필요에 넣습니다. '출금' 뒤 첫 금액(예: 12,300원)이 구매 금액, 그 사이 글이 지출명, 알림 속 날짜(없으면 알림이 온 날)가 구매 날짜입니다.";

/** How `pkg`'s alerts are read: its bank's own rule, else the default rule. */
const readRuleOf = (pkg: string) => BANK_PRESETS[pkg]?.rule ?? `기본 규칙: ${READ_RULE}`;

/** The dialog of one app (`app` = its notif_apps row). Edits stay local until 저장. */
function RuleEditor({ app, onClose }: { app: Row; onClose: () => void }) {
  const o = useLedgerOptions();
  const [rule, setRule] = useState<NotifRule>(() => ruleOf(app));
  const [label, setLabel] = useState(app.label ?? "");
  const [loc, setLoc] = useState<number | null>(app.location_id);
  // While saving, the dialog cannot be closed or saved again.
  const [saving, setSaving] = useState(false);
  const close = () => !saving && onClose();
  const save = async () => {
    if (saving) return;
    setSaving(true);
    try {
      // Only the starting values are kept (parsing fields of older versions are dropped).
      const r: NotifRule = { item_id: rule.item_id ?? null, status_id: rule.status_id ?? null };
      await db.upsert("notif_apps", { id: app.id, label, location_id: loc, rule_json: JSON.stringify(r) });
      onClose();
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setSaving(false);
    }
  };
  return (
    <Modal open form wide onClose={close} title={`${app.label || app.package} · 규칙 연결`} footer={<><button className="btn" onClick={close} disabled={saving}>취소</button><button className="btn primary" onClick={save} disabled={saving}>저장</button></>}>
      {/* Edits made while saving would not be in what is saved. */}
      <fieldset disabled={saving} className="bare-fieldset">
      <div className="grid2" style={{ gap: "0 12px" }}>
        <Field label="표시 이름"><input value={label} onChange={(e) => setLabel(e.target.value)} /></Field>
      </div>
      <div className="section-title" style={{ marginBottom: 2 }}>연결할 설정값</div>
      <p className="faint small" style={{ marginTop: 0 }}>이 앱 알림을 지출로 등록할 때 처음부터 채워 둘 값입니다. 알림 문구로는 품목을 알 수 없어서, 앱마다 하나를 정해 둡니다.</p>
      <div className="grid2" style={{ gap: "0 12px" }}>
        <Field label="결제 위치"><OptionSelect options={o.loc} value={loc} onChange={setLoc} setKey="expense.location" /></Field>
        <Field label="품목"><OptionSelect options={o.item} value={rule.item_id ?? null} onChange={(v) => setRule((r) => ({ ...r, item_id: v }))} setKey="expense.item" /></Field>
        <Field label="현재 상태" hint="선택 안 함이면 첫 번째 상태"><OptionSelect options={o.status} value={rule.status_id ?? null} onChange={(v) => setRule((r) => ({ ...r, status_id: v }))} setKey="expense.status" /></Field>
      </div>
      <p className="faint small">{readRuleOf(app.package)}</p>
      </fieldset>
    </Modal>
  );
}

/** The notif_apps list, the same query everywhere here (so an earlier read of it is reused). */
const useApps = () => useRows("notif_apps", { order: [["label", "asc"]] });

/**
 * The apps being read, one row each: the 설정값 it links to, and a button
 * to open its RuleEditor.
 * `icon`: the app's icon (the phone knows it); `onStop`: a "그만 읽기" button
 * (on the phone, which does the reading).
 */
export function RuleLinks({ icon, onStop, busy }: { icon?: (pkg: string) => string | undefined; onStop?: (app: Row) => void; busy?: string | null }) {
  const apps = useApps();
  const o = useLedgerOptions();
  const [edit, setEdit] = useState<Row | null>(null);
  const on = apps.rows.filter((a) => a.enabled);
  // "결제 위치 · 품목 · 상태" an expense from the app starts with.
  const startText = (a: Row) => {
    const v = startValues(a, o);
    const name = (list: { id: number; label: string }[], id: number | null) => list.find((x) => x.id === id)?.label ?? "없음";
    return `결제 위치 ${name(o.loc, v.location_id)} · 품목 ${name(o.item, v.item_id)} · 상태 ${name(o.status, v.status_id)}`;
  };
  return (
    <>
      {/* Until both are loaded: no "none chosen" message, and no rows that all say "없음". */}
      {apps.loading || !o.ready ? null : on.length === 0 ? (
        <Empty>알림을 읽는 앱이 없습니다. 휴대폰의 설정 › 알림 가계부에서 카드사·은행 앱을 고르면 여기에 나옵니다.</Empty>
      ) : (
        <div className="list">
          {on.map((a) => (
            <div key={a.id} className="list-row">
              {icon && <AppIcon src={icon(a.package)} />}
              <div className="grow" style={{ minWidth: 0 }}>
                {/* display:block, or the inline <b> would ignore the ellipsis and run under the button. */}
                <b className="ellipsis" style={{ display: "block" }}>{a.label || a.package}</b>
                <div className="faint small">{startText(a)}</div>
              </div>
              <button className="btn sm" onClick={() => setEdit(a)}>설정값 연결</button>
              {onStop && <button className="icon-btn" aria-label="그만 읽기" title="그만 읽기" disabled={busy === a.package} onClick={() => onStop(a)}><Icon svg={closeIcon} size={20} /></button>}
            </div>
          ))}
        </div>
      )}
      {edit && <RuleEditor app={edit} onClose={() => setEdit(null)} />}
    </>
  );
}

/** The ledger header's "규칙 연결" button: RuleLinks in a dialog. */
export function RuleLinksButton() {
  const [open, setOpen] = useState(false);
  // Read with the page, so the dialog is complete when it opens instead of growing.
  useApps();
  return (
    <>
      <button className="btn" onClick={() => setOpen(true)} aria-label="규칙 연결" title="알림으로 만든 지출에 처음부터 채울 선택값을 앱마다 정합니다"><Icon svg={linkIcon} /> <span className="btn-label">규칙 연결</span></button>
      {open && (
        <Modal open wide onClose={() => setOpen(false)} title="규칙 연결" footer={<button className="btn primary" onClick={() => setOpen(false)}>완료</button>}>
          <p className="muted small" style={{ marginTop: 0 }}>알림 앱마다, 그 알림으로 만든 지출에 처음부터 채울 결제 위치·품목·현재 상태를 정합니다. KB스타뱅킹·우리WON뱅킹·카카오뱅크는 은행마다 맞춘 규칙으로, 다른 앱은 기본 규칙으로 읽습니다. 기본 규칙: {READ_RULE}</p>
          <RuleLinks />
        </Modal>
      )}
    </>
  );
}

/** An app's icon, or an empty square of the same size. */
export function AppIcon({ src }: { src?: string }) {
  return src ? <img className="app-icon" src={src} alt="" /> : <span className="app-icon blank" />;
}
