import { useRows } from "../../../lib/hooks";
import { fmtDate, today } from "../../../lib/date";
import { link } from "../../../lib/links";
import { diaryPreview as previewOf } from "../../diary/preview";
import type { WidgetDef } from "./types";

/** 일기: 오늘 일기 쓰기와 최근 일기. */

// ---------- 일기 ----------
function DiaryView() {
  const t = today();
  const { rows, loading } = useRows("diary_entries", { filters: [{ col: "date", op: "<=", value: t }], order: [["date", "desc"]], limit: 15 });
  if (loading) return null;
  const mine = rows.find((r) => r.date === t);
  return (
    <>
      <div className="w-row" tabIndex={0} data-go={link.diaryDay(t)}>
        {mine ? (
          <>
            <b>오늘</b>
            <span className="ellipsis grow faint">{previewOf(mine) || "내용 없음"}</span>
          </>
        ) : (
          <b className="w-link">✏️ 오늘 일기 쓰기</b>
        )}
      </div>
      {rows.filter((r) => r.date !== t).map((r) => (
        <div key={r.id} className="w-row" tabIndex={0} data-go={link.diaryDay(r.date)}>
          <span className="meta">{fmtDate(r.date)}</span>
          <span className="ellipsis grow">{r.mood ? `${"★".repeat(r.mood)} ` : ""}{previewOf(r) || "내용 없음"}</span>
        </div>
      ))}
    </>
  );
}

export const diaryWidgets: WidgetDef[] = [
  { type: "diary", icon: "📔", label: "일기", desc: "오늘 일기 쓰기와 최근 일기", size: [2, 2], path: () => link.diaryDay(today()), View: DiaryView },
];
