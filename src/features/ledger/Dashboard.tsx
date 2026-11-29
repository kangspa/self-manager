import { useChoice, usePrefJson } from "../../lib/uiPrefs";
import { api } from "../../lib/api";
import { useLoad } from "../../lib/hooks";
import { addDays, dayDiff, fmtDate, today, won } from "../../lib/date";
import { Empty, Seg } from "../../components/ui";
import { BasisToggle, useBasis } from "./ledgerShared";
import { dashRange, DASH_PERIODS, DashPeriod } from "./ledgerMath";
import { isDay } from "../../lib/links";

/**
 * 가계부 > "대시보드" tab (rendered by Ledger.tsx).
 *
 * Flow: pick a period (this month / last month / 3 months / this year / a
 * custom range) and a day basis -> one Rust call, api.expenseDashboard, returns
 * every figure at once (total, count, by day/month, by item/location/status,
 * top 5, monthly subscription cost, subscriptions due in the next 30 days) ->
 * stat cards, a bar chart over time and horizontal bars per category.
 * The data reloads when expenses, subscriptions or option lists change.
 */

type Period = DashPeriod | "custom";

/** The [from, to] days of a period; "custom" uses the remembered pair. */
const range = (p: Period, custom: [string, string]): [string, string] => (p === "custom" ? custom : dashRange(p));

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

/**
 * Vertical bar chart over time. `data` keys are days ('YYYY-MM-DD') or months
 * ('YYYY-MM'); the key length decides which. Bars scale to the largest total.
 * Day labels show only the 1st and every 5th day to stay readable.
 */
function Bars({ data }: { data: { key: string; total: number }[] }) {
  const max = Math.max(1, ...data.map((d) => d.total));
  if (!data.length) return <Empty>데이터 없음</Empty>;
  const daily = data[0]?.key.length === 10;
  // Months of different years need the year to tell them apart.
  const years = !daily && data[0].key.slice(0, 4) !== data[data.length - 1].key.slice(0, 4);
  return (
    <div className="bars">
      {data.map((d) => (
        <div key={d.key} className="bar-col" title={`${d.key} · ${won(d.total)}`}>
          <div className="bar" style={{ height: `${(d.total / max) * 100}%` }} />
          <span className="bar-label">{daily ? (Number(d.key.slice(8)) === 1 || Number(d.key.slice(8)) % 5 === 0 ? Number(d.key.slice(8)) : " ") : years ? `${d.key.slice(2, 4)}.${Number(d.key.slice(5))}` : `${Number(d.key.slice(5))}월`}</span>
        </div>
      ))}
    </div>
  );
}

/**
 * Horizontal bars, one per category (item, location or status), each as a
 * share of `total`; a null label is "미지정" (unset). The bar color comes from
 * the option's color through the CSS variable --c.
 */
function HBars({ rows, total }: { rows: { label: string | null; color: string | null; total: number; count: number }[]; total: number }) {
  if (!rows.length) return <Empty>데이터 없음</Empty>;
  return (
    <div>
      {rows.map((r, i) => (
        <div key={i} className="hbar-row">
          <span className="ellipsis">{r.label ?? <span className="faint">미지정</span>}</span>
          <div className="hbar-track">
            <div className="hbar-fill" style={{ width: `${(r.total / Math.max(1, total)) * 100}%`, ["--c" as any]: r.color || "#9b9b9b" }} />
          </div>
          <span className="small" style={{ textAlign: "right" }}>
            {won(r.total)} <span className="faint">{Math.round((r.total / Math.max(1, total)) * 100)}%</span>
          </span>
        </div>
      ))}
    </div>
  );
}

/** The ledger dashboard screen. No props. */
export default function Dashboard() {
  // The period (and a custom range) is remembered, like the list's.
  const [p, setP] = useChoice<Period>("ledger.dash.period", ["month", "last", "3m", "year", "custom"], "month");
  const [custom, setCustom] = usePrefJson<[string, string]>("ledger.dash.custom", (v) =>
    Array.isArray(v) && v.length === 2 && v.every((x) => typeof x === "string" && isDay(x)) ? (v as [string, string]) : [addDays(today(), -30), today()],
  );
  const [from, to] = range(p, custom);
  const [basis, setBasis] = useBasis();
  const byPaid = basis === "paid";
  // useLoad(fn, deps, tables): rerun fn when deps change or any listed table is edited.
  const { data } = useLoad(() => api.expenseDashboard(from, to, byPaid), [from, to, byPaid], ["expenses", "subscriptions", "option_items"]);
  // Average over days that have actually passed (this month so far, not all 30).
  const end = to < today() ? to : today();
  const days = Math.max(1, dayDiff(from, end) + 1);
  const span = dayDiff(from, to) + 1;
  // Bars per day for month-sized ranges (custom up to 45 days), else per month.
  const daily = p === "month" || p === "last" || (p === "custom" && span <= 45);
  // Show every day (or month) of the range, including ones with no spending.
  const series = daily
    ? Array.from({ length: Math.max(0, span) }, (_, i) => {
        const k = addDays(from, i);
        return data?.by_day.find((d: any) => d.key === k) ?? { key: k, total: 0 };
      })
    : monthsBetween(from, to).map((k) => data?.by_month.find((d: any) => d.key === k) ?? { key: k, total: 0 });

  return (
    <div>
      <div className="row" style={{ marginBottom: 14 }}>
        <Seg value={p} items={[...DASH_PERIODS, ["custom", "직접 지정"]] as [Period, string][]} onChange={setP} />
        {p === "custom" && (
          <>
            <input type="date" value={custom[0]} onChange={(e) => setCustom([e.target.value, custom[1]])} />
            <span>~</span>
            <input type="date" value={custom[1]} onChange={(e) => setCustom([custom[0], e.target.value])} />
          </>
        )}
        <span className="muted small">{from} ~ {to}</span>
        <span className="spacer" />
        <BasisToggle value={basis} onChange={setBasis} />
      </div>
      {!data ? (
        <Empty>불러오는 중…</Empty>
      ) : (
        <>
          <div className="grid3">
            <div className="card stat"><span className="stat-label">총 지출</span><span className="stat-value">{won(data.total)}</span></div>
            <div className="card stat"><span className="stat-label">건수</span><span className="stat-value">{data.count}건</span></div>
            <div className="card stat"><span className="stat-label">하루 평균</span><span className="stat-value">{won(data.total / days)}</span></div>
            <div className="card stat"><span className="stat-label">정기 결제 (월 환산)</span><span className="stat-value">{won(data.subscription_monthly)}</span></div>
          </div>
          <div className="card section">
            <div className="section-title">{daily ? "일별 지출" : "월별 지출"} <span className="muted small">{byPaid ? "출금일 기준" : "구매일 기준"}</span></div>
            <Bars data={series ?? []} />
          </div>
          <div className="grid2 section">
            <div className="card"><div className="section-title">품목별</div><HBars rows={data.by_item} total={data.total} /></div>
            <div className="card"><div className="section-title">결제 위치별</div><HBars rows={data.by_location} total={data.total} /></div>
            <div className="card"><div className="section-title">상태별</div><HBars rows={data.by_status} total={data.total} /></div>
            <div className="card">
              <div className="section-title">큰 지출 TOP 5</div>
              {data.top.length === 0 && <Empty>없음</Empty>}
              {data.top.map((t: any) => (
                <div key={t.id} className="row nowrap" style={{ padding: "4px 0" }}>
                  <span className="meta" style={{ width: 70 }}>{fmtDate(t.day)}</span>
                  <span className="ellipsis grow">{t.name}</span>
                  <b className="small">{won(t.amount)}</b>
                </div>
              ))}
            </div>
          </div>
          <div className="card section">
            <div className="section-title">앞으로 30일 정기 결제 <span className="muted small">{won(data.upcoming.reduce((s: number, u: any) => s + (u.amount ?? 0), 0))}</span></div>
            {data.upcoming.length === 0 && <Empty>예정된 정기 결제 없음</Empty>}
            {data.upcoming.map((u: any, i: number) => (
              <div key={i} className="row nowrap" style={{ padding: "4px 0" }}>
                <span className="meta" style={{ width: 70 }}>{fmtDate(u.date)}</span>
                <span className="ellipsis grow">{u.name}</span>
                <span className="small">{won(u.amount)}</span>
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  );
}
