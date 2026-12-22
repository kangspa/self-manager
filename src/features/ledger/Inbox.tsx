import { isAndroid } from "../../lib/platform";
import { useEffect, useRef, useState } from "react";
import { useChoice } from "../../lib/uiPrefs";
import { Link } from "react-router-dom";
import { api, db, Parsed, Row } from "../../lib/api";
import { useRows } from "../../lib/hooks";
import { confirmDialog, Empty, Field, Modal, run, Seg, toast } from "../../components/ui";
import { Icon } from "../../components/Icon";
import syncIcon from "@material-symbols/svg-400/rounded/sync.svg?raw";
import editNoteIcon from "@material-symbols/svg-400/rounded/edit_note.svg?raw";
import deleteSweepIcon from "@material-symbols/svg-400/rounded/delete_sweep.svg?raw";
import warningIcon from "@material-symbols/svg-400/rounded/warning.svg?raw";
import { mmdd, won, ymd } from "../../lib/date";
import { ExpenseEditor } from "./ExpenseEditor";
import { useLedgerOptions } from "./ledgerShared";
import { BANK_PRESETS } from "./bankPresets";
import { startValues } from "./notifRule";

/**
 * 가계부 > "알림함" tab: withdrawal notifications captured on the Android phone
 * (and synced to other devices), waiting to become expenses.
 *
 * Flow: the phone stores notifications from the apps chosen in 설정 › 알림
 * 가계부 in the `notif_inbox` table with status pending -> this screen lists
 * them per status tab (확인 필요 / 등록함 / 무시함) and asks Rust
 * (api.notifSuggest) what each pending one reads as under its app's parsing
 * rule -> "지출로 등록" opens ExpenseEditor pre-filled; pressing 추가 there
 * calls api.notifRegister, which creates the expense and marks the
 * notification parsed in one step. "무시"/"되돌리기" just flip the status.
 * Android-only extras: permission check, "지금 가져오기", and TestModal.
 */

/**
 * "문구로 추가": types a notification by hand (pick the app, title, text) and
 * feeds it through the same ingest path as a real one, to test parsing rules
 * or record a notification pasted from elsewhere. Android only.
 * The banks with example texts (bankPresets) can be picked even when the app
 * is not on this phone, and offer example texts in their exact format.
 */
function TestModal({ apps, onClose }: { apps: Row[]; onClose: () => void }) {
  const choices: [string, string][] = [
    ...apps.map((a): [string, string] => [a.package, a.label || a.package]),
    ...Object.entries(BANK_PRESETS)
      .filter(([p]) => !apps.some((a) => a.package === p))
      .map(([p, b]): [string, string] => [p, `${b.label} (예시)`]),
  ];
  const [pkg, setPkg] = useState(choices[0]?.[0] ?? "");
  const [title, setTitle] = useState("");
  const [text, setText] = useState("");
  const samples = BANK_PRESETS[pkg]?.samples() ?? [];
  const add = async () => {
    // Not stored (app turned off, same text already there): run() shows the reason and the dialog stays open.
    const pending = await run(() => api.notifAddTyped({ package: pkg, title, text, posted_at: Date.now() }));
    if (pending === undefined) return;
    toast(pending ? "알림함의 확인 필요에 넣었습니다" : "출금 알림이 아니라서 무시함에 넣었습니다", "ok");
    onClose();
  };
  return (
    <Modal
      open
      onClose={onClose}
      title="알림 문구로 직접 추가"
      footer={
        <>
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn primary" onClick={add} disabled={!pkg}>추가</button>
        </>
      }
    >
      <p className="muted small" style={{ marginTop: 0 }}>PC에서 파싱 규칙을 확인하거나, 받은 알림 문구를 붙여넣어 기록할 때 씁니다.</p>
      <Field label="앱">
        <select value={pkg} onChange={(e) => setPkg(e.target.value)}>
          {choices.map(([p, label]) => <option key={p} value={p}>{label}</option>)}
        </select>
      </Field>
      {samples.length > 0 && (
        <div className="row" style={{ marginBottom: 10 }}>
          <span className="faint small">예시 문구:</span>
          {samples.map(([name, t, x]) => <button key={name} className="btn sm" onClick={() => { setTitle(t); setText(x); }}>{name}</button>)}
        </div>
      )}
      <Field label="알림 제목"><input value={title} onChange={(e) => setTitle(e.target.value)} /></Field>
      <Field label="알림 내용"><textarea rows={4} value={text} onChange={(e) => setText(e.target.value)} /></Field>
    </Modal>
  );
}

/** The notification inbox screen. No props. */
export default function Inbox() {
  const [tab, setTab] = useChoice("ledger.inbox.tab", ["pending", "parsed", "ignored"] as const, "pending");
  // The open editor: the expense draft (or the registered expense) and the notification it came from.
  const [edit, setEdit] = useState<{ row: Partial<Row>; inbox: Row } | null>(null);
  const [test, setTest] = useState(false);
  // Android notification-access permission: null = unknown / not Android.
  const [access, setAccess] = useState<boolean | null>(null);
  const o = useLedgerOptions();
  const apps = useRows("notif_apps", { order: [["label", "asc"]] });
  const { rows } = useRows("notif_inbox", { filters: [{ col: "status", op: "=", value: tab }], order: [["posted_at", "desc"]], limit: 300 });
  const appLabel = (p: string) => apps.rows.find((a) => a.package === p)?.label || BANK_PRESETS[p]?.label || p;
  // What each waiting notification reads as, under its app's rule.
  const [guess, setGuess] = useState<Record<number, Parsed | null>>({});
  useEffect(() => {
    if (tab !== "pending" || !rows.length) return;
    // `live` drops a late answer after the list changed (the cleanup below sets it false).
    let live = true;
    api
      .notifSuggest(rows.map((n) => ({ package: n.package, title: n.title ?? "", text: n.text ?? "", posted_at: n.posted_at })))
      .then((g) => live && setGuess(Object.fromEntries(rows.map((n, i) => [n.id, g[i] ?? null]))))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [tab, rows]);

  useEffect(() => {
    if (isAndroid) api.native<{ granted: boolean }>("notificationAccess").then((r) => setAccess(r.granted)).catch(() => setAccess(null));
  }, [isAndroid]);
  // Notifications stored under earlier, wider rules: the ones that are not
  // withdrawal alerts (card approvals, deposits, ads) move to 무시함, once per database.
  useEffect(() => {
    api.notifResort().then((n) => n > 0 && toast(`출금 알림이 아닌 알림(카드 승인·입금·광고 등) ${n}건을 무시함으로 옮겼습니다`, "ok"), () => {});
  }, []);

  // 지금 가져오기: when some came in, app/backendEvents says so and refreshes the list.
  const fetchNow = async () => {
    if ((await run(api.notifSync)) === 0) toast("새 결제 알림이 없습니다");
  };

  // 무시함 > 전체 삭제: every ignored notification (not only the ones listed).
  // A list read stops at 5000 rows, so it deletes 5000 at a time until none is left.
  const clearIgnored = async () => {
    const ignored = { filters: [{ col: "status", op: "=" as const, value: "ignored" }] };
    const total = (await db.stats("notif_inbox", ignored, "id", "posted_at")).count;
    if (!total) return;
    if (!(await confirmDialog(`무시함의 알림 ${total.toLocaleString("ko-KR")}건을 모두 삭제할까요? 되돌릴 수 없습니다.`, true))) return;
    await run(async () => {
      let deleted = 0;
      for (;;) {
        const batch = await db.list("notif_inbox", { ...ignored, limit: 5000 });
        if (!batch.length) break;
        await db.bulk(batch.map((n) => ({ table: "notif_inbox" as const, delete: n.id })));
        deleted += batch.length;
      }
      toast(`알림 ${deleted.toLocaleString("ko-KR")}건을 삭제했습니다`, "ok");
    });
  };

  // Opens the same editor as "지출 추가", filled with what was read; nothing
  // is saved until the user presses 추가 there.
  // Only the last press opens the editor: a slower check for an earlier
  // notification must not open (and link) the wrong one.
  const lastPress = useRef(0);
  const convert = async (n: Row) => {
    const press = ++lastPress.current;
    // The list can be behind a sync: another device may have registered it.
    const fresh = await db.get("notif_inbox", n.id);
    if (press !== lastPress.current) return;
    if (fresh?.status !== "pending") return toast(fresh ? "이미 처리된 알림입니다" : "알림함에서 지워진 알림입니다", "error");
    const app = apps.rows.find((a) => a.package === n.package);
    const g = guess[n.id];
    // Fallback purchase day: the local day the notification arrived (posted_at is epoch ms).
    const d = new Date(n.posted_at);
    const day = ymd(d);
    setEdit({
      inbox: n,
      row: {
        name: g?.name ?? n.title,
        amount: g?.amount ?? null,
        purchased_at: g?.purchased_at ?? day,
        // 결제 위치 / 항목 / 상태 as set for this app in its rule dialog.
        ...startValues(app, o),
        raw_text: `${n.title}\n${n.text}`,
        source: "notification",
      },
    });
  };

  return (
    <div>
      <div className="notice" style={{ marginBottom: 14 }}>
        {isAndroid ? (
          <>
            <Link to="/settings#notif">설정 › 알림 가계부</Link>에서 고른 앱의 알림이 <b>확인 필요</b>에 쌓입니다. <b>지출로 등록</b>을 누르면 알림에서 읽은 지출명·금액·날짜가 채워진 지출 추가 창이 열리고, 값을 확인·수정한 뒤 추가해야 기록됩니다.
          </>
        ) : (
          <>휴대폰(Android 앱)이 결제 알림에서 읽은 내용이 동기화되어 보입니다. 알림을 읽을 앱은 휴대폰의 설정 › 알림 가계부에서 고릅니다.</>
        )}
        {isAndroid && access === false && (
          <div className="row" style={{ marginTop: 8 }}>
            <b style={{ color: "var(--danger)" }}>알림 접근 권한이 꺼져 있습니다.</b>
            <button className="btn sm" onClick={() => api.native("openNotificationSettings")}>권한 설정 열기</button>
          </div>
        )}
      </div>
      {/* A Seg, not a second underlined tab bar under the ledger's own tabs. */}
      <div className="row" style={{ marginBottom: 8 }}>
        <Seg title="알림 상태" value={tab} onChange={setTab} items={[["pending", "확인 필요"], ["parsed", "등록함"], ["ignored", "무시함"]]} />
        <span className="spacer" />
        {/* The phone's fetch / type-in buttons stay on this tab's own row (the app header
            keeps the ledger-wide buttons, the same on every tab); icons only on a phone. */}
        {isAndroid && (
          <>
            <button className="btn ledger-icon-m" aria-label="지금 가져오기" title="지금 가져오기" onClick={fetchNow}>
              <Icon svg={syncIcon} /> <span className="btn-label">지금 가져오기</span>
            </button>
            <button className="btn ledger-icon-m" aria-label="문구로 추가" title="문구로 추가" onClick={() => setTest(true)}>
              <Icon svg={editNoteIcon} /> <span className="btn-label">문구로 추가</span>
            </button>
          </>
        )}
        {/* Belongs to the 무시함 list only, so it stays beside these tabs. */}
        {tab === "ignored" && rows.length > 0 && (
          <button className="btn danger ledger-icon-m" aria-label="무시함 전체 삭제" title="무시함 전체 삭제" onClick={clearIgnored}>
            <Icon svg={deleteSweepIcon} /> <span className="btn-label">전체 삭제</span>
          </button>
        )}
      </div>
      {rows.length === 0 ? (
        // On Android with no app chosen yet, a real button goes to the setting (not just text naming it).
        <Empty action={!apps.rows.length && isAndroid ? <Link className="btn" to="/settings#notif">알림 가계부 설정 열기</Link> : undefined}>
          {apps.rows.length ? "알림이 없습니다" : isAndroid ? "알림을 읽을 앱을 먼저 고르세요" : "휴대폰에서 알림을 읽을 앱을 고르면 여기에 보입니다"}
        </Empty>
      ) : (
        <div className="list">
          {rows.map((n) => (
            // .edit-row: on a phone the buttons drop under the text instead of squeezing it.
            <div key={n.id} className="list-row edit-row">
              <div className="grow">
                <div className="row nowrap"><span className="badge">{appLabel(n.package)}</span><b className="ellipsis">{n.title}</b></div>
                <div className="small muted" style={{ whiteSpace: "pre-wrap" }}>{n.text}</div>
                <div className="faint small">{new Date(n.posted_at).toLocaleString("ko-KR")}</div>
                {tab === "pending" && n.id in guess && (
                  <div className="inbox-guess">
                    {guess[n.id] ? (
                      <>
                        <span className="muted">읽은 값 </span>
                        <b>{won(guess[n.id]!.amount)}</b> · {guess[n.id]!.name} · {mmdd(guess[n.id]!.purchased_at)}
                        {guess[n.id]!.cancel && <b style={{ color: "var(--danger)" }}> · 취소·환불 알림일 수 있어요</b>}
                        {guess[n.id]!.hint && <div className="faint small"><Icon svg={warningIcon} label="주의" /> {guess[n.id]!.hint}</div>}
                      </>
                    ) : (
                      <span className="faint">금액을 읽지 못했습니다. 등록할 때 직접 입력하세요</span>
                    )}
                  </div>
                )}
              </div>
              <div className="edit-tools">
                {tab === "pending" && (
                  <>
                    <button className="btn sm primary" onClick={() => convert(n)}>지출로 등록</button>
                    <button className="btn sm" onClick={() => db.upsert("notif_inbox", { id: n.id, status: "ignored" })}>무시</button>
                  </>
                )}
                {tab === "parsed" && n.expense_id && <button className="btn sm" onClick={async () => { const e = await db.get("expenses", n.expense_id); if (e) setEdit({ row: e, inbox: n }); }}>지출 보기</button>}
                {tab === "ignored" && <button className="btn sm" onClick={() => db.upsert("notif_inbox", { id: n.id, status: "pending" })}>되돌리기</button>}
              </div>
            </div>
          ))}
        </div>
      )}
      {edit && (
        <ExpenseEditor
          // A new editor per notification, so a draft never carries over to another.
          key={`${edit.inbox.id}-${edit.row.id ?? "new"}`}
          row={edit.row}
          // Only an expense the user actually added moves the notification to
          // 등록함; the backend refuses one that is already registered.
          create={edit.row.id ? undefined : (r) => api.notifRegister(edit.inbox.id, r)}
          onClose={() => setEdit(null)}
        />
      )}
      {test && <TestModal apps={apps.rows} onClose={() => setTest(false)} />}
    </div>
  );
}
