import { useState } from "react";
import { useChoice } from "../../lib/uiPrefs";
import { richPlain } from "../../lib/rich";
import { Link } from "react-router-dom";
import { api } from "../../lib/api";
import { useLoad, useRows } from "../../lib/hooks";
import { addDays, monthRange, parseYmd, today, weekHead, weekRange, WEEKDAYS, ym } from "../../lib/date";
import { useWeekStart } from "../../lib/weekStart";
import { Chip, Empty, PageHeader, Seg } from "../../components/ui";
import { PresetIcon } from "../../components/EmojiPicker";
import { DailyIcon } from "../../components/icons";
import { DayModal } from "./DayModal";

export default function Daily() {
  useWeekStart();
  const [mode, setMode] = useChoice("daily.mode", ["week", "month"] as const, "week");
  const [anchor, setAnchor] = useState(today());
  const [open, setOpen] = useState<string | null>(null);
  const presets = useRows("daily_presets", { filters: [{ col: "archived", op: "=", value: 0 }], order: [["sort", "asc"], ["id", "asc"]] });
  const [from, to] = mode === "week" ? weekRange(anchor) : (() => { const [a, b] = monthRange(parseYmd(anchor)); return [weekRange(a)[0], weekRange(b)[1]] as const; })();
  const { data } = useLoad(() => api.dailyView(from, to), [from, to], ["daily_logs", "daily_rules", "daily_presets"]);
  const days: string[] = [];
  for (let d = from; d <= to; d = addDays(d, 1)) days.push(d);
  const pmap = new Map(presets.rows.map((p) => [p.id, p]));
  const t = today();
  const shift = (n: number) => {
    if (mode === "week") setAnchor(addDays(anchor, 7 * n));
    else {
      const d = parseYmd(anchor);
      d.setMonth(d.getMonth() + n, 1);
      setAnchor(`${ym(d)}-01`);
    }
  };
  const a = parseYmd(anchor);

  const cell = (d: string, compact: boolean) => {
    const day = data?.[d] ?? { planned: [], logs: [] };
    const loggedIds = new Set(day.logs.map((l) => l.preset_id));
    const pending = day.planned.filter((id) => !loggedIds.has(id));
    const checks = day.logs.filter((l) => !l.note);
    const notes = day.logs.filter((l) => l.note);
    const dd = parseYmd(d);
    return (
      <div key={d} className={`daily-day ${d === t ? "today" : ""}`} onClick={() => setOpen(d)} style={compact ? { minHeight: 96, opacity: mode === "month" && dd.getMonth() !== a.getMonth() ? 0.45 : 1 } : undefined}>
        <div className="daily-day-h">
          <span className={dd.getDay() === 0 ? "sun" : dd.getDay() === 6 ? "sat" : ""}>{compact ? dd.getDate() : `${dd.getMonth() + 1}/${dd.getDate()} ${WEEKDAYS[dd.getDay()]}`}</span>
          {pending.length > 0 && <span className="faint small">{pending.length} 남음</span>}
        </div>
        <div className="row" style={{ gap: 4 }}>
          {checks.map((l) => { const p = pmap.get(l.preset_id); return p ? <Chip key={l.id} label={compact && p.emoji ? "" : p.label} color={p.color} icon={p.emoji ? <PresetIcon emoji={p.emoji} color={p.color} size={16} /> : undefined} /> : null; })}
          {pending.map((id) => { const p = pmap.get(id); return p ? <Chip key={`p${id}`} label={compact && p.emoji ? "" : p.label} color={p.color} icon={p.emoji ? <PresetIcon emoji={p.emoji} color={p.color} size={16} /> : undefined} faded /> : null; })}
        </div>
        {!compact && notes.map((l) => (
          <div key={l.id} className="daily-note" style={{ ["--c" as any]: pmap.get(l.preset_id)?.color }}>{richPlain(l.note)}</div>
        ))}
        {compact && notes.length > 0 && <span className="faint small">✎ {notes.length}</span>}
      </div>
    );
  };

  return (
    <div>
      <PageHeader title="일일 관리" icon={<DailyIcon size={26} />} sub="매일 할 일과 한 일을 한눈에" actions={<Link to="/settings#daily" className="btn">항목·반복 설정</Link>} />
      <div className="row" style={{ marginBottom: 14 }}>
        <Seg value={mode} items={[["week", "주"], ["month", "월"]]} onChange={setMode} />
        <button className="icon-btn" onClick={() => shift(-1)}>‹</button>
        <b>{mode === "week" ? `${from.slice(5).replace("-", "/")} ~ ${to.slice(5).replace("-", "/")}` : `${a.getFullYear()}년 ${a.getMonth() + 1}월`}</b>
        <button className="icon-btn" onClick={() => shift(1)}>›</button>
        <button className="btn sm" onClick={() => setAnchor(today())}>오늘</button>
      </div>
      {presets.rows.length === 0 && <Empty>설정에서 매일 체크할 항목(운동, 독서 등)을 먼저 만들어 주세요</Empty>}
      {mode === "week" ? (
        <div className="daily-week">{days.map((d) => cell(d, false))}</div>
      ) : (
        <div className="daily-week month" style={{ gridTemplateColumns: "repeat(7, minmax(44px, 1fr))", gap: 4 }}>
          {weekHead().map((w) => <div key={w} className="faint small" style={{ textAlign: "center" }}>{w}</div>)}
          {days.map((d) => cell(d, true))}
        </div>
      )}
      {open && <DayModal date={open} day={data?.[open] ?? { planned: [], logs: [] }} presets={presets.rows} onClose={() => setOpen(null)} />}
    </div>
  );
}
