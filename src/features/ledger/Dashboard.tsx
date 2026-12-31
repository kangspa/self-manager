import { useChoice, usePrefJson } from "../../lib/uiPrefs";
import { api, db, onChange, type Row, type Table } from "../../lib/api";
import { ItemExpenses, type PickedItem } from "./ItemExpenses";
import { useMediaQuery, useLoad } from "../../lib/hooks";
import { addDays, dayDiff, fmtDate, today, won } from "../../lib/date";
import { Empty, run, Seg, toast, useEscLayer } from "../../components/ui";
import { BasisToggle, useBasis } from "./ledgerShared";
import { RangeBoxes } from "../../components/DayBox";
import { dashRange, DASH_PERIODS, DashPeriod, unnamed } from "./ledgerMath";
import { isDay } from "../../lib/links";
import { placePopup, POPUP_GRACE_MS } from "../../lib/safeArea";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

/**
 * 가계부 > "대시보드" tab (rendered by Ledger.tsx).
 *
 * Flow: pick a period (this month / last month / 3 months / this year / a
 * custom range) and a day basis -> one Rust call, api.expenseDashboard, returns
 * every figure at once (total, count, by day/month, by item/location/status,
 * top 5, monthly subscription cost, subscriptions due in the next 30 days) ->
 * stat cards, a bar chart over time and horizontal bars per category.
 * The data reloads when expenses, subscriptions or option lists change.
 * Everything drawn comes from the loaded result (its own days, basis and kind
 * of bars), so the old period stays whole until the new one is there.
 */

type Period = DashPeriod | "custom";

/** The [from, to] days of a period; "custom" uses the remembered pair. */
const range = (p: Period, custom: [string, string]): [string, string] => (p === "custom" ? custom : dashRange(p));

/** What the figures are computed from; a write to one of these reloads them. */
const TABLES: Table[] = ["expenses", "subscriptions", "option_items"];

/** A loaded dashboard (`d`, from Rust) with the choice it answers: its days, basis and whether the bars are days. */
type Loaded = { key: string; from: string; to: string; byPaid: boolean; daily: boolean; d: any };

// The last result, so coming back to this tab draws it at once instead of
// "불러오는 중…". Dropped as soon as one of its tables is written ("*": another
// profile, a merge); `writes` keeps out a result read before such a write.
let last: Loaded | null = null;
let writes = 0;
onChange((t) => {
  if (t !== "*" && !(TABLES as string[]).includes(t)) return;
  last = null;
  writes++;
});

/** Every month from `a` to `b` ('YYYY-MM-DD'), as 'YYYY-MM'. */
function monthsBetween(a: string, b: string) {
  const out: string[] = [];
  let y = Number(a.slice(0, 4));
  let m = Number(a.slice(5, 7));
  const ey = Number(b.slice(0, 4));
  const em = Number(b.slice(5, 7));
  while (y < ey || (y === ey && m <= em)) {
    out.push(`${y}-${String(m).padStart(2, "0")}`);
    if (++m > 12) (m = 1), y++;
  }
  return out;
}

/** One item's share of a bar (a by_month_item / by_day_item row); a null label is "미지정". */
type Split = { id: number | null; label: string | null; color: string | null; total: number; count: number };
/** One bar: a day ('YYYY-MM-DD') or month ('YYYY-MM'), its total and its split by item (largest first). */
type BarDatum = { key: string; total: number; items: Split[] };

/** How long a finger must rest on a bar to show its breakdown, in ms (like a widget's long press). */
const HOLD_MS = 500;

/**
 * The open breakdown: which bar, where (the pointer or the bar), and how it
 * opened. `held`: by a long press - it stays until a press outside it that
 * began POPUP_GRACE_MS or more after it opened. Otherwise it is a hover (or
 * keyboard focus) tip that goes when the mouse leaves (or focus moves on).
 */
type Tip = { key: string; x: number; y: number; held: boolean };

/** A bar's day or month in words: "11월 5일" or "2026년 11월". */
const barTitle = (key: string) =>
  key.length === 10 ? `${Number(key.slice(5, 7))}월 ${Number(key.slice(8))}일` : `${key.slice(0, 4)}년 ${Number(key.slice(5, 7))}월`;

/** An item's share of the bar, in whole percent ("<1%" for a sliver). */
function share(part: number, total: number) {
  if (total <= 0) return "";
  const p = (part / total) * 100;
  return p > 0 && p < 1 ? "<1%" : `${Math.round(p)}%`;
}

/** The breakdown box of one bar: its total, then each item's amount and share. */
function BarTip({ d, held, at }: { d: BarDatum; held: boolean; at: React.RefObject<HTMLDivElement | null> }) {
  return (
    <div ref={at} className={`bar-tip ${held ? "" : "hover"}`} role="tooltip" onContextMenu={(e) => e.preventDefault()}>
      <div className="bar-tip-head">
        <b>{barTitle(d.key)}</b>
        <b>{won(d.total)}</b>
      </div>
      {d.items.length === 0 && <div className="faint">지출 없음</div>}
      {d.items.map((it) => (
        <div key={it.id ?? "none"} className="bar-tip-row">
          <span className="dot" style={{ ["--c" as any]: it.color || "#9b9b9b" }} />
          <span className="ellipsis">{it.label ?? <span className="faint">미지정</span>}</span>
          <span>{won(it.total)}</span>
          <span className="faint pct">{share(it.total, d.total)}</span>
        </div>
      ))}
    </div>
  );
}

/** A bar's label under it: a day number (only the 1st and every 5th), "11월", or "25.11" when years differ. */
function barLabel(key: string, years: boolean) {
  if (key.length === 10) {
    const day = Number(key.slice(8));
    return day === 1 || day % 5 === 0 ? day : " ";
  }
  return years ? `${key.slice(2, 4)}.${Number(key.slice(5))}` : `${Number(key.slice(5))}월`;
}

/**
 * Vertical bar chart over time. `data` keys are days ('YYYY-MM-DD') or months
 * ('YYYY-MM'); the key length decides which. Bars scale to the largest total.
 * Day labels show only the 1st and every 5th day to stay readable.
 *
 * Each bar's split by item shows in a box (BarTip): while the mouse is over
 * the bar, while the bar has keyboard focus, or - on a touch screen - after a
 * finger rests on it for HOLD_MS. A long-pressed box stays open, and for its
 * first POPUP_GRACE_MS ignores presses: the WebView can still send events for
 * the press that opened it (see the widget menu in features/home/Home).
 */
function Bars({ data }: { data: BarDatum[] }) {
  const [tip, setTip] = useState<Tip | null>(null);
  // The long press: its timer and where the finger went down (null once it moved or fired).
  const timer = useRef<number | undefined>(undefined);
  const start = useRef<{ x: number; y: number } | null>(null);
  // When the held box opened, and the button of a press that began on the
  // backdrop after the grace time (null: none, or it began too early).
  const openedAt = useRef(0);
  const backPress = useRef<number | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const cur = tip ? data.find((d) => d.key === tip.key) : undefined;

  const stopHold = () => {
    window.clearTimeout(timer.current);
    start.current = null;
  };
  useEffect(() => () => window.clearTimeout(timer.current), []);
  // The bar went away (another period chosen): close its box, backdrop included.
  useEffect(() => {
    if (tip && !cur) setTip(null);
  }, [tip, cur]);
  // Placed by its measured size before it paints, and again when the visible area changes.
  useLayoutEffect(() => {
    const el = box.current;
    if (!tip || !el) return;
    const place = () => placePopup(el, tip.x, tip.y);
    place();
    const vv = window.visualViewport;
    (vv ?? window).addEventListener("resize", place);
    return () => (vv ?? window).removeEventListener("resize", place);
  }, [tip]);
  // Escape (a phone's back button) closes a held box.
  useEscLayer(!!tip?.held, () => setTip(null));

  const hold = (key: string, x: number, y: number) => {
    stopHold();
    navigator.vibrate?.(15);
    openedAt.current = performance.now();
    backPress.current = null;
    setTip({ key, x, y, held: true });
  };
  // A hover box sits just below-right of the pointer and follows it.
  const hover = (key: string, x: number, y: number) => {
    if (tip?.held) return;
    if (tip?.key === key && box.current) {
      placePopup(box.current, x + 14, y + 14);
      return;
    }
    setTip({ key, x: x + 14, y: y + 14, held: false });
  };
  const unhover = (key: string) => setTip((t) => (t && !t.held && t.key === key ? null : t));

  const max = Math.max(1, ...data.map((d) => d.total));
  // As tall as the chart, so the cards below stay where they are.
  if (!data.some((d) => d.total)) return <div className="bars-empty"><Empty>이 기간에 지출이 없습니다</Empty></div>;
  const daily = data[0]?.key.length === 10;
  // Months of different years need the year to tell them apart.
  const years = !daily && data[0].key.slice(0, 4) !== data[data.length - 1].key.slice(0, 4);
  return (
    <>
      <div className="bars">
        {data.map((d) => (
          <div
            key={d.key}
            className={`bar-col ${tip?.key === d.key ? "on" : ""}`}
            tabIndex={0}
            aria-label={`${barTitle(d.key)} ${won(d.total)}`}
            onPointerEnter={(e) => e.pointerType === "mouse" && hover(d.key, e.clientX, e.clientY)}
            onPointerMove={(e) => {
              if (e.pointerType === "mouse") return hover(d.key, e.clientX, e.clientY);
              const s = start.current;
              if (s && Math.hypot(e.clientX - s.x, e.clientY - s.y) > 10) stopHold(); // scrolling, not holding
            }}
            onPointerLeave={(e) => e.pointerType === "mouse" && unhover(d.key)}
            onPointerDown={(e) => {
              if (e.pointerType === "mouse" || !e.isPrimary) return;
              const { clientX: x, clientY: y } = e;
              start.current = { x, y };
              window.clearTimeout(timer.current);
              timer.current = window.setTimeout(() => hold(d.key, x, y), HOLD_MS);
            }}
            onPointerUp={stopHold}
            onPointerCancel={stopHold}
            // A long press can bring the WebView's own contextmenu (before or
            // instead of the timer): it opens the box too, never the browser menu.
            onContextMenu={(e) => {
              e.preventDefault();
              const s = start.current;
              if (s) hold(d.key, s.x, s.y);
            }}
            onFocus={(e) => {
              if (tip?.held || !e.currentTarget.matches(":focus-visible")) return;
              const r = e.currentTarget.getBoundingClientRect();
              setTip({ key: d.key, x: r.left, y: r.bottom + 4, held: false });
            }}
            onBlur={() => unhover(d.key)}
          >
            <div className="bar" style={{ height: `${(d.total / max) * 100}%` }} />
            <span className="bar-label">{barLabel(d.key, years)}</span>
          </div>
        ))}
      </div>
      {tip &&
        cur &&
        createPortal(
          <>
            {/* A held box closes like the widget menu: when a press that began
                on the backdrop after the grace time ends (its click, or the
                contextmenu of a right click / long press). */}
            {tip.held && (
              <div
                className="ctx-back"
                onPointerDown={(e) => { backPress.current = performance.now() - openedAt.current >= POPUP_GRACE_MS ? e.button : null; }}
                onClick={() => backPress.current === 0 && setTip(null)}
                onContextMenu={(e) => {
                  e.preventDefault();
                  if (backPress.current !== null) setTip(null);
                }}
              />
            )}
            <BarTip d={cur} held={tip.held} at={box} />
          </>,
          document.body,
        )}
    </>
  );
}

/**
 * Horizontal bars, one per category (item, location or status), each as a
 * share of `total`; a null label reads as `unnamed` (ledgerMath). The bar color comes from
 * the option's color through the CSS variable --c.
 */
type HBarRow = { id?: number | null; label: string | null; color: string | null; total: number; count: number };
/**
 * With `onPick` each bar is a button (a click, or Enter/Space from the
 * keyboard) that hands its row up; 품목별 uses it to open that item's expenses.
 */
function HBars({ rows, total, onPick, pickHint }: { rows: HBarRow[]; total: number; onPick?: (r: HBarRow) => void; pickHint?: string }) {
  if (!rows.length) return <Empty>이 기간에 지출이 없습니다</Empty>;
  return (
    <div>
      {rows.map((r, i) => {
        const pct = Math.round((r.total / Math.max(1, total)) * 100);
        const body = (
          <>
            <span className="ellipsis">{r.label ?? <span className="faint">{unnamed(r)}</span>}</span>
            <div className="hbar-track">
              {/* --c is a CSS custom property, which React's style type does not list. */}
              <div className="hbar-fill" style={{ width: `${(r.total / Math.max(1, total)) * 100}%`, ["--c" as string]: r.color || "#9b9b9b" }} />
            </div>
            <span className="small" style={{ textAlign: "right" }}>
              {won(r.total)} <span className="faint">{pct}%</span>
            </span>
          </>
        );
        return onPick ? (
          <button
            // Keyed by the option, not the index: an edit can reorder the bars, and focus must stay on its item.
            // GROUP BY puts every no-option row in one bar, so "none" is unique and stable too.
            key={r.id ?? "none"}
            type="button"
            className="hbar-row row-btn pick"
            onClick={() => onPick(r)}
            title={pickHint}
            aria-label={`${r.label ?? unnamed(r)} ${won(r.total)} ${pct}%, ${r.count}건. ${pickHint ?? ""}`}
          >
            {body}
          </button>
        ) : (
          <div key={i} className="hbar-row">{body}</div>
        );
      })}
    </div>
  );
}

/** The ledger dashboard screen. `onEdit` opens an expense (from 큰 지출 TOP 5 and the 품목별 detail dialog). */
export default function Dashboard({ onEdit }: { onEdit: (r: Row) => void }) {
  const narrow = useMediaQuery("(max-width: 760px)");
  const [picked, setPicked] = useState<PickedItem | null>(null);
  // The period (and a custom range) is remembered, like the list's.
  const [p, setP] = useChoice<Period>("ledger.dash.period", ["month", "last", "3m", "year", "custom"], "month");
  const [custom, setCustom] = usePrefJson<[string, string]>("ledger.dash.custom", (v) =>
    Array.isArray(v) && v.length === 2 && v.every((x) => typeof x === "string" && isDay(x)) ? (v as [string, string]) : [addDays(today(), -30), today()],
  );
  const [from, to] = range(p, custom);
  const [basis, setBasis] = useBasis();
  const byPaid = basis === "paid";
  // Bars per day for month-sized ranges (custom up to 45 days), else per month.
  const daily = p === "month" || p === "last" || (p === "custom" && dayDiff(from, to) < 45);
  const key = [from, to, byPaid, daily].join();
  // useLoad(fn, deps, tables): rerun fn when deps change or any listed table is edited.
  const loaded = useLoad(async (): Promise<Loaded> => {
    const at = writes;
    const r: Loaded = { key, from, to, byPaid, daily, d: await api.expenseDashboard(from, to, byPaid) };
    if (at === writes) last = r;
    return r;
  }, [key], TABLES).data;
  const shown = loaded ?? (last?.key === key ? last : null);
  // An end moved past the other one takes the other along, so the range is never
  // backwards; an emptied box is ignored (the saved pair needs two days).
  // Changing a day of any period makes it 기간 지정.
  const pick = (a: string | null, b: string | null) => {
    if (!a || !b) return;
    setCustom([a, b]);
    if (p !== "custom") setP("custom");
  };

  return (
    <div>
      <div className="row dash-bar">
        {/* "최근" is left out on a phone, so all of them fit the line. */}
        <Seg fill title="기간" value={p} items={[...DASH_PERIODS.map(([k, text]) => [k, narrow ? text.replace("최근 ", "") : text] as const), ["custom", "기간 지정"]] as [Period, string][]} onChange={setP} />
        {/* Every period shows its days in the boxes, so 기간 지정 adds nothing to the row. */}
        <RangeBoxes from={from} to={to} onFrom={(v) => pick(v, v && v > to ? v : to)} onTo={(v) => pick(v && v < from ? v : from, v)} />
        <span className="spacer" />
        <BasisToggle value={basis} onChange={setBasis} />
      </div>
      {/* Another choice's figures are dimmed; the delay keeps a quick answer from flickering. */}
      {shown ? (
        <div aria-busy={shown.key !== key} style={shown.key !== key ? { opacity: 0.5, transition: "opacity .15s .15s" } : undefined}>
          <Figures v={shown} onPick={setPicked} onEdit={onEdit} />
        </div>
      ) : <Empty>불러오는 중…</Empty>}
      {picked && <ItemExpenses item={picked} from={from} to={to} basis={basis} onClose={() => setPicked(null)} onEdit={onEdit} />}
    </div>
  );
}

/** The cards and charts of a loaded dashboard. `onPick`: an item bar was pressed; `onEdit`: a TOP 5 expense. */
function Figures({ v, onPick, onEdit }: { v: Loaded; onPick: (item: PickedItem) => void; onEdit: (r: Row) => void }) {
  const { from, to, byPaid, daily, d: data } = v;
  // Average over days that have actually passed (this month so far, not all 30).
  const end = to < today() ? to : today();
  const days = Math.max(1, dayDiff(from, end) + 1);
  // Show every day (or month) of the range, including ones with no spending,
  // each with its split by item.
  const splits = new Map<string, Split[]>();
  for (const r of (daily ? data.by_day_item : data.by_month_item) ?? []) {
    const list = splits.get(r.key) ?? [];
    list.push(r);
    splits.set(r.key, list);
  }
  const bar = (k: string, rows: any[] | undefined): BarDatum => ({ key: k, total: rows?.find((d: any) => d.key === k)?.total ?? 0, items: splits.get(k) ?? [] });
  const series = daily
    ? Array.from({ length: Math.max(0, dayDiff(from, to) + 1) }, (_, i) => bar(addDays(from, i), data.by_day))
    : monthsBetween(from, to).map((k) => bar(k, data.by_month));
  return (
    <>
      <div className="dash-stats">
        <div className="card stat"><span className="stat-label">총 지출</span><span className="stat-value">{won(data.total)}</span></div>
        <div className="card stat"><span className="stat-label">건수</span><span className="stat-value">{data.count}건</span></div>
        <div className="card stat"><span className="stat-label">하루 평균</span><span className="stat-value">{won(data.total / days)}</span></div>
        <div className="card stat"><span className="stat-label">정기 결제 (월 환산)</span><span className="stat-value">{won(data.subscription_monthly)}</span></div>
      </div>
      <div className="card section">
        <div className="section-title">{daily ? "일별 지출" : "월별 지출"} <span className="muted small">{byPaid ? "출금일 기준" : "구매일 기준"}</span></div>
        <Bars data={series} />
      </div>
      <div className="grid2 dash-grid section">
        <div className="card">
          <div className="section-title">품목별 <span className="faint small">눌러서 내역 보기</span></div>
          <HBars rows={data.by_item} total={data.total} pickHint="이 품목의 지출 내역 보기" onPick={(r) => onPick({ id: r.id ?? null, label: r.label, color: r.color })} />
        </div>
        <div className="card"><div className="section-title">결제 위치별</div><HBars rows={data.by_location} total={data.total} /></div>
        <div className="card"><div className="section-title">상태별</div><HBars rows={data.by_status} total={data.total} /></div>
        <div className="card">
          <div className="section-title">큰 지출 TOP 5 <span className="faint small">눌러서 열기</span></div>
          {data.top.length === 0 && <Empty>이 기간에 지출이 없습니다</Empty>}
          {data.top.map((t: any) => (
            <button key={t.id} type="button" className="row-btn dash-top" onClick={() => void run(async () => { const r = await db.get("expenses", t.id); if (r) onEdit(r); else toast("지출을 찾을 수 없습니다 (지워졌을 수 있습니다)", "error"); })}>
              <span className="meta" style={{ width: 70 }}>{fmtDate(t.day)}</span>
              <span className="ellipsis grow">{t.name}</span>
              <b className="small">{won(t.amount)}</b>
            </button>
          ))}
        </div>
      </div>
      <div className="card section">
        <div className="section-title">앞으로 30일 정기 결제 <span className="muted small">{won(data.upcoming.reduce((s: number, u: any) => s + (u.amount ?? 0), 0))}</span></div>
        {data.upcoming.length === 0 && <Empty>앞으로 30일 안에 나갈 정기 결제가 없습니다</Empty>}
        {data.upcoming.map((u: any, i: number) => (
          <div key={i} className="row nowrap" style={{ padding: "4px 0" }}>
            <span className="meta" style={{ width: 70 }}>{fmtDate(u.date)}</span>
            <span className="ellipsis grow">{u.name}</span>
            <span className="small">{won(u.amount)}</span>
          </div>
        ))}
      </div>
    </>
  );
}
