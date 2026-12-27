import { api, Filter, Row } from "../../../lib/api";
import { useKeyedLoad, useRows, useStats } from "../../../lib/hooks";
import { addDays, fmtDate, monthRange, parseYmd, relTs, today, won } from "../../../lib/date";
import { Basis, basisCol, dashRange, DASH_PERIODS, DashPeriod, monthsAgo } from "../../ledger/ledgerMath";
import { getTemplates, ListTemplate, listPath, templateQuery, templateSummary, useTemplates } from "../../ledger/ledgerTemplates";
import { setPref } from "../../../lib/uiPrefs";
import { link } from "../../../lib/links";
import { liveIds as live } from "../../../lib/filters";
import { mmdd as md } from "../../../lib/date";
import { F, ids, labelOf, Note, pick, Seg, useOpts } from "./shared";
import type { Cfg, ConfigProps, ViewProps, WidgetDef } from "./types";
import receiptIcon from "@material-symbols/svg-400/rounded/receipt_long.svg?raw";
import chartIcon from "@material-symbols/svg-400/rounded/bar_chart.svg?raw";
import repeatIcon from "@material-symbols/svg-400/rounded/event_repeat.svg?raw";
import bellIcon from "@material-symbols/svg-400/rounded/notifications.svg?raw";

/**
 * 가계부: 가계부 리스트, 대시보드, 정기 결제, 알림함.
 * Four ledger widgets, each opening its tab of the ledger page:
 *   expenses   - 가계부 리스트: the expenses of one 리스트 template, with a total
 *   ledgerDash - the period's total, daily average and share per item
 *   subs       - subscription payments due in the next 7 / 14 / 30 days
 *   inbox      - payment notifications (phone) still waiting to be checked
 * Used by: widgets/index.ts.
 */

// ---------- 가계부 리스트 ----------
/*
 * Widget type "expenses" (the type name is stored in layouts and never
 * changes). It shows one template of 가계부 > 리스트 (cfg.template = the
 * template id; ledger/ledgerTemplates.ts). A widget added since templates
 * exist starts with the stamp `v: 2` (WidgetDef.initCfg). Widgets saved before
 * (the old "지출 내역" widget) have neither `v` nor `template` - including ones
 * never configured, whose cfg is {} ("이번 달") - and keep showing exactly what
 * they showed (LegacyExpensesView) until a template is chosen in their settings.
 */
const EX_RANGES = [["month", "이번 달"], ["1", "최근 1개월"], ["3", "최근 3개월"], ["6", "최근 6개월"], ["12", "최근 1년"], ["all", "전체 기간"]] as const;
const BASES = [["purchase", "구매일"], ["paid", "출금일"], ["delivery", "배송일"]] as const;
const ORDERS = [["desc", "최신순"], ["asc", "오래된순"]] as const;
/** The stamp of a widget made since templates exist (see above). */
const TEMPLATE_ERA: Cfg = { v: 2 };
/** The template id the widget shows, or null (none chosen). */
const tplOf = (cfg: Cfg) => (typeof cfg.template === "string" && cfg.template ? cfg.template : null);
/** A widget from before templates: no template chosen and no stamp. */
const isLegacy = (cfg: Cfg) => !tplOf(cfg) && cfg.v !== TEMPLATE_ERA.v;
/** The legacy widget's period, as its note and settings name it. */
const legacyLabel = (cfg: Cfg) => labelOf(EX_RANGES, pick(cfg.range, EX_RANGES, "month"));
/** The template shown: the chosen one; with none chosen, the first. */
function chosen(cfg: Cfg, list: ListTemplate[]) {
  const id = tplOf(cfg);
  return id ? list.find((t) => t.id === id) : list[0];
}

/**
 * The 50 first expenses of the chosen template (its range, basis, sort and
 * filters), with count and sum over all matching ones (not just the 50).
 * Each row opens that expense on the template's page.
 */
function ExpensesView(p: ViewProps) {
  const [list] = useTemplates();
  if (isLegacy(p.cfg)) return <LegacyExpensesView {...p} />;
  const t = chosen(p.cfg, list);
  if (!t) return <Note>{tplOf(p.cfg) ? "고른 템플릿이 지워졌습니다. 설정값 변경에서 다시 고르세요" : "가계부 › 리스트에서 템플릿을 만들어 주세요"}</Note>;
  return <TemplateView t={t} />;
}
function TemplateView({ t }: { t: ListTemplate }) {
  const loc = useOpts("expense.location");
  const item = useOpts("expense.item");
  const status = useOpts("expense.status");
  const { col, filters, order } = templateQuery(t, { loc: loc.rows, item: item.rows, status: status.rows });
  const { rows, fresh } = useRows("expenses", { filters, order, limit: 50 });
  const st = useStats("expenses", { filters }, "amount", col);
  const day = (r: Row) => (t.basis === "paid" ? r.paid_at || r.purchased_at : t.basis === "delivery" ? r.expected_delivery : r.purchased_at) ?? "";
  // Wait for the option sets: until then the filters would be dropped (an unfiltered flash).
  if (!(loc.ready && item.ready && status.ready) || !fresh) return null;
  return (
    <>
      <div className="w-sum" style={{ opacity: st?.stale ? 0.5 : undefined }}>{!st ? "계산 중…" : st.ok ? <>{st.count.toLocaleString("ko-KR")}건 · <b>{won(st.sum)}</b></> : "합계를 계산하지 못했습니다"}</div>
      {rows.length === 0 && <Note>지출이 없습니다</Note>}
      {rows.map((r) => (
        <div key={r.id} className="w-row" tabIndex={0} data-go={`${listPath(t.id)}?edit=${r.id}`}>
          <span className="meta">{md(day(r))}</span>
          <span className="ellipsis grow">{r.name || "이름 없음"}</span>
          <span className="meta">{won(r.amount)}</span>
        </div>
      ))}
    </>
  );
}
/** Settings: which template (made and edited in 가계부 › 리스트). */
function ExpensesConfig({ cfg, set }: ConfigProps) {
  const [list] = useTemplates();
  const legacy = isLegacy(cfg);
  // The stored choice ("" = none). With none, a placeholder option stands
  // for it, so picking any template (even the first) always stores it.
  const id = tplOf(cfg) ?? "";
  const gone = !!id && !list.some((t) => t.id === id);
  const shown = legacy ? undefined : chosen(cfg, list);
  return (
    <div className="stack">
      <F label="템플릿">
        <select aria-label="템플릿" value={id} onChange={(e) => e.target.value && set({ template: e.target.value })}>
          {legacy && <option value="">이전 설정 그대로 ({legacyLabel(cfg)})</option>}
          {!legacy && !id && <option value="">{list.length ? `첫 템플릿 (자동: ${list[0].name})` : "템플릿 없음"}</option>}
          {gone && <option value={id}>지워진 템플릿 (다시 고르세요)</option>}
          {list.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
        </select>
      </F>
      {/* Its own line, kept while empty: choosing a template must not move the dialog's buttons. */}
      <div className="faint small ellipsis" style={{ minHeight: "1.55em" }} title={shown ? templateSummary(shown) : undefined}>{shown ? templateSummary(shown) : ""}</div>
      <div className="faint small">템플릿은 가계부 › 리스트에서 만들고 고칩니다.</div>
    </div>
  );
}
/**
 * The note beside the widget's title: the template's name (or the legacy
 * period). A component reading the synced templates, so a rename or delete
 * shows at once.
 */
function ExpensesNote({ cfg }: { cfg: Cfg }) {
  const [list] = useTemplates();
  if (isLegacy(cfg)) return <>{legacyLabel(cfg)}</>;
  const t = chosen(cfg, list);
  return <>{t ? t.name : tplOf(cfg) ? "지워진 템플릿" : "템플릿 없음"}</>;
}

/**
 * An old "지출 내역" widget (no template): the 50 first expenses for its own
 * settings (period, which date counts, sort, filters), with count and sum.
 * Each row opens that expense (link.expense).
 */
function LegacyExpensesView({ cfg }: ViewProps) {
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
      <div className="w-sum" style={{ opacity: st?.stale ? 0.5 : undefined }}>{!st ? "계산 중…" : st.ok ? <>{st.count.toLocaleString("ko-KR")}건 · <b>{won(st.sum)}</b></> : "합계를 계산하지 못했습니다"}</div>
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
  {
    type: "expenses",
    icon: receiptIcon,
    label: "가계부 리스트",
    desc: "가계부 › 리스트의 템플릿 하나로 본 지출과 합계",
    size: [2, 2],
    initCfg: TEMPLATE_ERA,
    // Read at tap time, so always the current templates.
    path: (c) => (isLegacy(c) ? "/ledger/list" : listPath(chosen(c, getTemplates())?.id)),
    note: (c) => <ExpensesNote cfg={c} />,
    View: ExpensesView,
    Config: ExpensesConfig,
  },
  { type: "ledgerDash", icon: chartIcon, label: "가계부 대시보드", desc: "기간 안의 총 지출, 하루 평균, 품목별 비율", size: [2, 2], path: () => "/ledger/dashboard", note: (c) => labelOf(DASH_PERIODS, pick(c.period, DASH_PERIODS, "month")), View: DashView, Config: DashConfig },
  { type: "subs", icon: repeatIcon, label: "정기 결제", desc: "앞으로 며칠 안에 나갈 정기 결제", size: [2, 2], path: () => "/ledger/subs", note: (c) => `${pick(c.days, SUB_DAYS, 7)}일 안`, View: SubsView, Config: SubsConfig },
  { type: "inbox", icon: bellIcon, label: "알림함", desc: "확인이 필요한 결제 알림", size: [2, 2], path: () => "/ledger/inbox", onOpen: () => setPref("ledger.inbox.tab", "pending"), View: InboxView },
];
