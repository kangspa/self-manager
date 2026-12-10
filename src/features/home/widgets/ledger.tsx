import { api, Filter, Row } from "../../../lib/api";
import { useKeyedLoad, useOptions, useRows, useStats } from "../../../lib/hooks";
import { addDays, fmtDate, monthRange, parseYmd, relTs, today, won } from "../../../lib/date";
import { Basis, basisCol, dashRange, DASH_PERIODS, DashPeriod, monthsAgo } from "../../ledger/ledgerMath";
import { setPref } from "../../../lib/uiPrefs";
import { MultiFilter } from "../../../components/MultiFilter";
import { link } from "../../../lib/links";
import { liveIds as live } from "../../../lib/filters";
import { mmdd as md } from "../../../lib/date";
import { F, ids, labelOf, Note, pick, Seg, useOpts } from "./shared";
import type { ConfigProps, ViewProps, WidgetDef } from "./types";
import receiptIcon from "@material-symbols/svg-400/rounded/receipt_long.svg?raw";
import chartIcon from "@material-symbols/svg-400/rounded/bar_chart.svg?raw";
import repeatIcon from "@material-symbols/svg-400/rounded/event_repeat.svg?raw";
import bellIcon from "@material-symbols/svg-400/rounded/notifications.svg?raw";

/**
 * 가계부: 지출 내역, 대시보드, 정기 결제, 알림함.
 * Four ledger widgets, each opening its tab of the ledger page:
 *   expenses   - expenses in a period with filters, sort and a total
 *   ledgerDash - the period's total, daily average and share per item
 *   subs       - subscription payments due in the next 7 / 14 / 30 days
 *   inbox      - payment notifications (phone) still waiting to be checked
 * Used by: widgets/index.ts.
 */

// ---------- 지출 내역 ----------
const EX_RANGES = [["month", "이번 달"], ["1", "최근 1개월"], ["3", "최근 3개월"], ["6", "최근 6개월"], ["12", "최근 1년"], ["all", "전체 기간"]] as const;
const BASES = [["purchase", "구매일"], ["paid", "출금일"], ["delivery", "배송일"]] as const;
const ORDERS = [["desc", "최신순"], ["asc", "오래된순"]] as const;
/**
 * The 50 first expenses for the settings (period, which date counts, sort,
 * filters), with count and sum over all matching ones (not just the 50).
 * Each row opens that expense (link.expense).
 */
function ExpensesView({ cfg }: ViewProps) {
  const loc = useOpts("expense.location");
  const item = useOpts("expense.item");
  const status = useOpts("expense.status");
  const basis: Basis = pick(cfg.basis, BASES, "purchase");
  const range = pick(cfg.range, EX_RANGES, "month");
  const order = pick(cfg.order, ORDERS, "desc");
  // The date column the period applies to (purchase, payment or delivery date).
  const col = basisCol(basis);
  // [from, to] are whole days, both included; null = no bound.
  const [from, to] = range === "month" ? monthRange(new Date()) : range === "all" ? [null, null] : [monthsAgo(Number(range)), today()];
  const filters: Filter[] = [];
  if (from) filters.push({ col, op: ">=", value: from });
  // The column may hold "YYYY-MM-DD HH:MM": "<day> 99" sorts after any time
  // of that day, so the last day is included whole.
  if (to) filters.push({ col, op: "<", value: `${to} 99` });
  // "All time" by delivery date: only expenses that have one.
  if (!from && !to && basis === "delivery") filters.push({ col, op: "notnull" });
  // The three option filters (place, item, status), deleted options dropped.
  ([["location_id", "loc", loc.rows], ["item_id", "item", item.rows], ["status_id", "status", status.rows]] as const).forEach(([c, k, opts]) => {
    const l = live(ids(cfg[k]), opts);
    if (l.length) filters.push({ col: c, op: "in", value: l });
  });
  const ready = loc.ready && item.ready && status.ready;
  const { rows, fresh } = useRows("expenses", { filters, order: [[col, order], ["id", order]], limit: 50 });
  const st = useStats("expenses", { filters }, "amount", col);
  // The date shown on a row: the chosen basis (payment falls back to purchase).
  const day = (r: Row) => (basis === "paid" ? r.paid_at || r.purchased_at : basis === "delivery" ? r.expected_delivery : r.purchased_at) ?? "";
  if (!ready || !fresh) return null;
  return (
    <>
      <div className="w-sum">{!st ? "계산 중…" : st.ok ? <>{st.count.toLocaleString("ko-KR")}건 · <b>{won(st.sum)}</b></> : "합계를 계산하지 못했습니다"}</div>
      {rows.length === 0 && <Note>지출이 없습니다</Note>}
      {rows.map((r) => (
        <div key={r.id} className="w-row" tabIndex={0} data-go={link.expense(r.id)}>
          <span className="meta">{md(day(r))}</span>
          <span className="ellipsis grow">{r.name || "이름 없음"}</span>
          <span className="meta">{won(r.amount)}</span>
        </div>
      ))}
    </>
  );
}
/** Settings: period, date basis, sort and the three option filters. */
function ExpensesConfig({ cfg, set }: ConfigProps) {
  const loc = useOptions("expense.location");
  const item = useOptions("expense.item");
  const status = useOptions("expense.status");
  return (
    <div className="stack">
      <F label="기간">
        <select value={pick(cfg.range, EX_RANGES, "month")} onChange={(e) => set({ range: e.target.value })}>
          {EX_RANGES.map(([k, l]) => <option key={k} value={k}>{l}</option>)}
        </select>
      </F>
      <F label="날짜 기준"><Seg value={pick(cfg.basis, BASES, "purchase")} items={BASES} onChange={(basis) => set({ basis })} /></F>
      <F label="정렬"><Seg value={pick(cfg.order, ORDERS, "desc")} items={ORDERS} onChange={(order) => set({ order })} /></F>
      <F label="필터 (고르지 않으면 전체)">
        <div className="row">
          <MultiFilter label="결제 위치" options={loc} value={ids(cfg.loc)} onChange={(v) => set({ loc: v })} />
          <MultiFilter label="품목" options={item} value={ids(cfg.item)} onChange={(v) => set({ item: v })} />
          <MultiFilter label="상태" options={status} value={ids(cfg.status)} onChange={(v) => set({ status: v })} />
        </div>
      </F>
    </div>
  );
}

// ---------- 가계부 대시보드 ----------
const DASH_BASES = [["purchase", "구매일"], ["paid", "출금일"]] as const;
/**
 * The dashboard's headline numbers for a period (computed in Rust), with as
 * many item bars as the widget's height leaves room for.
 */
function DashView({ cfg, h }: ViewProps) {
  const p: DashPeriod = pick(cfg.period, DASH_PERIODS, "month");
  const byPaid = cfg.basis === "paid";
  const [from, to] = dashRange(p);
  // The result is tagged with the settings it was loaded for: useLoad keeps the
  // previous result while a new one loads, and old figures must not show
  // under a new period.
  const key = `${from}|${to}|${byPaid}`;
  const d = useKeyedLoad(key, () => api.expenseDashboard(from, to, byPaid), ["expenses", "subscriptions", "option_items"]);
  if (!d) return <Note>불러오는 중…</Note>;
  // Daily average over the days so far (a current period has not ended yet).
  const end = to < today() ? to : today();
  const days = Math.max(1, Math.round((parseYmd(end).getTime() - parseYmd(from).getTime()) / 86400000) + 1);
  const items = (d.by_item as { label: string | null; color: string | null; total: number }[]).slice(0, Math.max(0, h * 2 - 1));
  return (
    <>
      <div className="w-big">{won(d.total)}</div>
      <div className="faint small">{d.count}건 · 하루 평균 {won(d.total / days)}</div>
      {items.map((r, i) => (
        <div key={i} className="w-hbar">
          <span className="ellipsis">{r.label ?? "미지정"}</span>
          <div className="hbar-track"><div className="hbar-fill" style={{ width: `${(r.total / Math.max(1, d.total)) * 100}%`, ["--c" as any]: r.color || "#9b9b9b" }} /></div>
          <span className="meta">{won(r.total)}</span>
        </div>
      ))}
    </>
  );
}
/** Settings: period and date basis (purchase or payment date). */
function DashConfig({ cfg, set }: ConfigProps) {
  return (
    <div className="stack">
      <F label="기간"><Seg value={pick(cfg.period, DASH_PERIODS, "month")} items={DASH_PERIODS} onChange={(period) => set({ period })} /></F>
      <F label="날짜 기준"><Seg value={pick(cfg.basis, DASH_BASES, "purchase")} items={DASH_BASES} onChange={(basis) => set({ basis })} /></F>
    </div>
  );
}

// ---------- 정기 결제 ----------
const SUB_DAYS = [[7, "7일"], [14, "14일"], [30, "30일"]] as const;
/**
 * Upcoming subscription payments (the schedule is computed in Rust,
 * api.subscriptionSchedule) with their count and total. Tagged with its key
 * like DashView.
 */
function SubsView({ cfg }: ViewProps) {
  const days = pick(cfg.days, SUB_DAYS, 7);
  const t = today();
  const list = useKeyedLoad(`${t}|${days}`, () => api.subscriptionSchedule(t, addDays(t, days)), ["subscriptions"]);
  if (!list) return null;
  if (!list.length) return <Note>예정된 결제 없음</Note>;
  return (
    <>
      <div className="w-sum">{list.length}건 · <b>{won(list.reduce((s, x) => s + (x.amount ?? 0), 0))}</b></div>
      {list.map((s, i) => (
        <div key={i} className="w-row">
          <span className="meta">{fmtDate(s.date)}</span>
          <span className="ellipsis grow">{s.name}</span>
          <span className="meta">{won(s.amount)}</span>
        </div>
      ))}
    </>
  );
}
const SubsConfig = ({ cfg, set }: ConfigProps) => (
  <F label="앞으로 며칠"><Seg value={pick(cfg.days, SUB_DAYS, 7)} items={SUB_DAYS} onChange={(days) => set({ days })} /></F>
);

// ---------- 알림함 ----------
// At most this many are loaded; the count then reads "100건 이상".
const INBOX_MAX = 100;
/** Pending payment notifications, newest first, with the app they came from. */
function InboxView() {
  const { rows, loading } = useRows("notif_inbox", { filters: [{ col: "status", op: "=", value: "pending" }], order: [["posted_at", "desc"], ["id", "desc"]], limit: INBOX_MAX });
  const apps = useRows("notif_apps").rows;
  if (!rows.length) return loading ? null : <Note>확인할 결제 알림이 없습니다</Note>;
  const app = (p: string) => apps.find((a) => a.package === p)?.label || p;
  return (
    <>
      <div className="w-sum">확인 필요 <b>{rows.length >= INBOX_MAX ? `${INBOX_MAX}건 이상` : `${rows.length}건`}</b></div>
      {rows.map((n) => (
        <div key={n.id} className="w-row">
          <span className="ellipsis grow"><span className="faint">{app(n.package)} · </span>{n.text || n.title}</span>
          <span className="meta">{relTs(n.posted_at)}</span>
        </div>
      ))}
    </>
  );
}

export const ledgerWidgets: WidgetDef[] = [
  { type: "expenses", icon: receiptIcon, label: "지출 내역", desc: "미리 정한 기간·필터·정렬로 본 지출과 합계", size: [2, 2], path: () => "/ledger/list", note: (c) => labelOf(EX_RANGES, pick(c.range, EX_RANGES, "month")), View: ExpensesView, Config: ExpensesConfig },
  { type: "ledgerDash", icon: chartIcon, label: "가계부 대시보드", desc: "기간 안의 총 지출, 하루 평균, 품목별 비율", size: [2, 2], path: () => "/ledger/dashboard", note: (c) => labelOf(DASH_PERIODS, pick(c.period, DASH_PERIODS, "month")), View: DashView, Config: DashConfig },
  { type: "subs", icon: repeatIcon, label: "정기 결제", desc: "앞으로 며칠 안에 나갈 정기 결제", size: [2, 2], path: () => "/ledger/subs", note: (c) => `${pick(c.days, SUB_DAYS, 7)}일 안`, View: SubsView, Config: SubsConfig },
  { type: "inbox", icon: bellIcon, label: "알림함", desc: "확인이 필요한 결제 알림", size: [2, 2], path: () => "/ledger/inbox", onOpen: () => setPref("ledger.inbox.tab", "pending"), View: InboxView },
];
