import { ReactNode, useEffect, useState } from "react";
import { api, db, NotifPreview, ParseRule, Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";
import { won } from "../../lib/date";
import { Empty, Field, Modal, OptionSelect, toast } from "../../components/ui";
import { BANK_PRESETS } from "./bankPresets";
import { useLedgerOptions } from "./ledgerShared";
import { isCustom, NotifRule, ruleOf, sameParse, startValues, withoutParse } from "./notifRule";

/*
 * 규칙 연결 (rule links): for each app whose notifications are read, how they
 * are read (the parsing rule, as regexes the user can see and change) and
 * which 설정값 (결제 위치 · 품목 · 현재 상태) an expense from it starts with.
 * Works on the PC too: it edits the synced notif_apps rows, and the phone
 * reads with the new rule after the next sync.
 * Used by: features/ledger/Ledger (the "규칙 연결" header button),
 * features/settings/NotifSection (the 알림 가계부 settings tab).
 */

/** Where an app's reading comes from, for its list row and the dialog's top line. */
const ruleKind = (app: Row) => (isCustom(ruleOf(app)) ? "직접 만든 규칙" : BANK_PRESETS[app.package] ? "기본 규칙" : "자동 판단");

// The regex boxes: monospace, no spell check or auto-capitalising.
const reProps = { className: "mono", spellCheck: false, autoCapitalize: "off", autoCorrect: "off" } as const;
// notif.rs field names -> what the dialog calls them (for "this regex does not work").
const FIELD_NAMES: Record<string, string> = { match_regex: "필수 정규식", amount_regex: "금액 정규식", name_regex: "지출명 정규식", date_regex: "날짜 정규식" };

/**
 * The dialog of one app (`app` = its notif_apps row). Edits stay local until
 * 저장. A bank app with a built-in rule opens with that rule filled in, so it
 * can be read and changed; saving it unchanged keeps using the built-in rule
 * (and so gets later fixes of it). The test box runs the unsaved rule in Rust
 * (api.notifPreview) on a typed or recent notification.
 */
function RuleEditor({ app, onClose }: { app: Row; onClose: () => void }) {
  const o = useLedgerOptions();
  const [rule, setRule] = useState<NotifRule>(() => ruleOf(app));
  // The built-in rule (undefined = still asking, null = the app has none).
  const [preset, setPreset] = useState<ParseRule | null | undefined>(undefined);
  const [label, setLabel] = useState(app.label ?? "");
  const [loc, setLoc] = useState<number | null>(app.location_id);
  const [title, setTitle] = useState("");
  const [text, setText] = useState("");
  const [res, setRes] = useState<NotifPreview | undefined>(undefined);
  // The app's last 5 notifications, offered as one-click test input.
  const recent = useRows("notif_inbox", { filters: [{ col: "package", op: "=", value: app.package }], order: [["posted_at", "desc"]], limit: 5 });
  useEffect(() => {
    api.notifPreset(app.package).then((p) => {
      setPreset(p);
      // No rule of the user's own (yet): show the built-in one in the boxes.
      if (p) setRule((r) => (isCustom(r) ? r : { ...r, ...p }));
    }, () => setPreset(null));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [app.package]);
  const set = <K extends keyof NotifRule>(k: K, v: NotifRule[K]) => setRule((r) => ({ ...r, [k]: v }));
  // What will be stored: nothing of the parsing rule when it is the built-in one.
  const toStore = (): NotifRule => (preset && sameParse(rule, preset)) || !isCustom(rule) ? withoutParse(rule) : rule;
  const usesPreset = !!preset && sameParse(rule, preset);
  const test = async () => setRes(await api.notifPreview(toStore(), title, text, app.package));
  // While saving, the dialog cannot be closed or saved again: a 취소 / Esc
  // during the regex check must not be followed by the write anyway.
  const [saving, setSaving] = useState(false);
  const close = () => !saving && onClose();
  const save = async () => {
    if (saving) return;
    setSaving(true);
    try {
      const r = toStore();
      // A regex Rust cannot compile would make the app's notifications all go to 무시함.
      const { errors } = await api.notifPreview(r, "", "", app.package);
      if (errors.length) return toast(`${errors.map((e) => FIELD_NAMES[e] ?? e).join(", ")}이(가) 올바른 정규식이 아닙니다`, "error");
      await db.upsert("notif_apps", { id: app.id, label, location_id: loc, rule_json: JSON.stringify(r) });
      onClose();
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setSaving(false);
    }
  };
  const reset = () => setRule((r) => ({ ...withoutParse(r), ...(preset ?? {}) }));
  const bank = BANK_PRESETS[app.package];
  const status: ReactNode =
    preset === undefined ? null : usesPreset ? (
      <>기본 규칙을 씁니다{bank && ` · ${bank.rule}`} 아래 칸은 그 규칙입니다. 고쳐서 저장하면 직접 만든 규칙으로 읽습니다.</>
    ) : isCustom(rule) ? (
      <>직접 만든 규칙으로 읽습니다.{" "}<button className="btn sm" onClick={reset}>{preset ? "기본 규칙으로 되돌리기" : "규칙 비우기 (자동 판단)"}</button></>
    ) : preset ? (
      <>칸이 모두 비어 있으면 기본 규칙을 씁니다.{" "}<button className="btn sm" onClick={reset}>기본 규칙 보기</button></>
    ) : (
      <>규칙이 없어 자동으로 판단합니다: 금액(예: 12,300원)이 보이는 알림을 지출로 읽습니다. 아래 칸을 채우면 그 규칙대로 읽습니다.</>
    );
  const errs = res?.errors ?? [];
  return (
    <Modal open wide onClose={close} title={`${app.label || app.package} · 규칙 연결`} footer={<><button className="btn" onClick={close} disabled={saving}>취소</button><button className="btn primary" onClick={save} disabled={saving}>{saving ? "저장 중…" : "저장"}</button></>}>
      {/* Edits made while saving would not be in what is saved. */}
      <fieldset disabled={saving} className="bare-fieldset">
      {status && <div className="notice" style={{ marginBottom: 10 }}>{status}</div>}
      <div className="grid2" style={{ gap: "0 12px" }}>
        <Field label="표시 이름"><input value={label} onChange={(e) => setLabel(e.target.value)} /></Field>
      </div>
      <div className="section-title" style={{ marginBottom: 2 }}>연결할 설정값</div>
      <p className="faint small" style={{ marginTop: 0 }}>이 앱 알림을 지출로 등록할 때 처음부터 채워 둘 값입니다. 알림 문구로는 품목을 알 수 없어서, 앱마다 하나를 정해 둡니다.</p>
      <div className="grid2" style={{ gap: "0 12px" }}>
        <Field label="결제 위치"><OptionSelect options={o.loc} value={loc} onChange={setLoc} setKey="expense.location" /></Field>
        <Field label="품목"><OptionSelect options={o.item} value={rule.item_id ?? null} onChange={(v) => set("item_id", v)} setKey="expense.item" /></Field>
        <Field label="현재 상태" hint="선택 안 함이면 첫 번째 상태"><OptionSelect options={o.status} value={rule.status_id ?? null} onChange={(v) => set("status_id", v)} setKey="expense.status" /></Field>
      </div>
      <div className="section-title" style={{ marginBottom: 2 }}>읽는 규칙</div>
      <p className="faint small" style={{ marginTop: 0 }}>정규식은 제목(첫 줄)과 내용(다음 줄)을 이은 글에서 찾습니다. ^ $ 는 그 글 전체의 처음과 끝이며, 줄마다 쓰려면 맨 앞에 (?m) 을 붙입니다. 괄호 ( ) 로 묶은 첫 부분을 값으로 씁니다.</p>
      <div className="grid2" style={{ gap: "0 12px" }}>
        <Field label="필수 정규식" hint="이 정규식에 맞는 알림만 읽고 나머지는 무시함으로 보냅니다. 비우면 조건 없음"><input {...reProps} value={rule.match_regex ?? ""} onChange={(e) => set("match_regex", e.target.value)} placeholder="^\[출금\]" /></Field>
        <Field label="금액 정규식" hint="비우면 '12,300원' 같은 금액을 자동으로 찾습니다"><input {...reProps} value={rule.amount_regex ?? ""} onChange={(e) => set("amount_regex", e.target.value)} placeholder="결제금액\s*([\d,]+)" /></Field>
        <Field label="포함 키워드" hint="쉼표로 구분. 하나라도 있어야 읽습니다. 예: 결제,승인"><input value={rule.include ?? ""} onChange={(e) => set("include", e.target.value)} /></Field>
        <Field label="제외 키워드" hint="하나라도 있으면 무시합니다. 예: 광고,이벤트"><input value={rule.exclude ?? ""} onChange={(e) => set("exclude", e.target.value)} /></Field>
        <Field label="지출명 가져오기">
          <select value={rule.name_source || "auto"} onChange={(e) => set("name_source", e.target.value)}>
            <option value="auto">자동 (카드 승인 문구는 가맹점, 아니면 제목)</option>
            <option value="title">알림 제목</option>
            <option value="text">알림 내용 첫 줄</option>
            <option value="regex">정규식</option>
          </select>
        </Field>
        {rule.name_source === "regex" ? (
          <Field label="지출명 정규식"><input {...reProps} value={rule.name_regex ?? ""} onChange={(e) => set("name_regex", e.target.value)} placeholder="상품명:\s*(.+)" /></Field>
        ) : <div />}
        <Field label="구매 날짜">
          <select value={rule.date_source || "auto"} onChange={(e) => set("date_source", e.target.value)}>
            <option value="auto">알림 속 날짜 (없으면 알림이 온 날)</option>
            <option value="posted">알림이 온 날</option>
          </select>
        </Field>
        {(rule.date_source || "auto") === "auto" && (
          <Field label="날짜 정규식 (선택)" hint="괄호 두 개 = 월, 일. 비우면 '11/28 13:20' 같은 날짜를 자동으로 찾습니다"><input {...reProps} value={rule.date_regex ?? ""} onChange={(e) => set("date_regex", e.target.value)} placeholder="(\d{1,2})/(\d{1,2})" /></Field>
        )}
      </div>
      <div className="card" style={{ marginTop: 6 }}>
        <div className="section-title">규칙 테스트</div>
        {recent.rows.length > 0 && (
          <div className="row" style={{ marginBottom: 8 }}>
            <span className="faint small">최근 알림:</span>
            {recent.rows.map((r) => <button key={r.id} className="btn sm" onClick={() => { setTitle(r.title ?? ""); setText(r.text ?? ""); }}>{(r.title ?? "").slice(0, 12) || "알림"}</button>)}
          </div>
        )}
        <Field label="알림 제목"><input value={title} onChange={(e) => setTitle(e.target.value)} /></Field>
        <Field label="알림 내용"><textarea rows={3} value={text} onChange={(e) => setText(e.target.value)} placeholder="홍*동님 12,300원 일시불 승인 11/11 13:20 스타벅스" /></Field>
        <button className="btn sm" onClick={test}>테스트</button>
        {res && (
          <div className="notice" style={{ marginTop: 8 }}>
            {errs.length > 0 ? (
              <b style={{ color: "var(--danger)" }}>{errs.map((e) => FIELD_NAMES[e] ?? e).join(", ")}이(가) 올바른 정규식이 아닙니다.</b>
            ) : res.parsed ? (
              <>지출명 <b>{res.parsed.name}</b> · 금액 <b>{won(res.parsed.amount)}</b> · 날짜 <b>{res.parsed.purchased_at}</b></>
            ) : (
              "규칙에 맞지 않거나 금액을 찾지 못해 무시함으로 갑니다"
            )}
          </div>
        )}
      </div>
      </fieldset>
    </Modal>
  );
}

/**
 * The apps being read, one row each: where its reading comes from, the
 * 설정값 it links to, and a button to open its RuleEditor.
 * `icon`: the app's icon (the phone knows it); `onStop`: a "그만 읽기" button
 * (on the phone, which does the reading).
 */
export function RuleLinks({ icon, onStop, busy }: { icon?: (pkg: string) => string | undefined; onStop?: (app: Row) => void; busy?: string | null }) {
  const apps = useRows("notif_apps", { order: [["label", "asc"]] });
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
      {on.length === 0 ? (
        <Empty>알림을 읽는 앱이 없습니다. 휴대폰의 설정 › 알림 가계부에서 카드사·은행 앱을 고르면 여기에 나옵니다.</Empty>
      ) : (
        <div className="list">
          {on.map((a) => (
            <div key={a.id} className="list-row">
              {icon && <AppIcon src={icon(a.package)} />}
              <div className="grow" style={{ minWidth: 0 }}>
                <b className="ellipsis">{a.label || a.package}</b> <span className="chip" style={{ ["--c" as any]: ruleKind(a) === "자동 판단" ? "#9b9b9b" : "#4b8bf5" }}>{ruleKind(a)}</span>
                <div className="faint small">{startText(a)}</div>
              </div>
              <button className="btn sm" onClick={() => setEdit(a)}>규칙·연결</button>
              {onStop && <button className="icon-btn" aria-label="그만 읽기" title="그만 읽기" disabled={busy === a.package} onClick={() => onStop(a)}>✕</button>}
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
  return (
    <>
      <button className="btn sm" onClick={() => setOpen(true)} title="알림을 읽는 규칙과, 그 지출에 처음부터 채울 선택값을 앱마다 정합니다">🔗 규칙 연결</button>
      {open && (
        <Modal open wide onClose={() => setOpen(false)} title="규칙 연결" footer={<button className="btn primary" onClick={() => setOpen(false)}>완료</button>}>
          <p className="muted small" style={{ marginTop: 0 }}>알림 앱마다 알림을 읽는 규칙(정규식)과, 그 알림으로 만든 지출에 처음부터 채울 결제 위치·품목·현재 상태를 정합니다.</p>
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
