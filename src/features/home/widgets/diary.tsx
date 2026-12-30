import { useRows, useToday } from "../../../lib/hooks";
import { parseYmd, today, WEEKDAYS } from "../../../lib/date";
import { link } from "../../../lib/links";
import { diaryPreview as previewOf, moodStars } from "../../diary/preview";
import type { WidgetDef } from "./types";
import { Icon } from "../../../components/Icon";
import diaryIcon from "@material-symbols/svg-400/rounded/auto_stories.svg?raw";
import editIcon from "@material-symbols/svg-400/rounded/edit.svg?raw";

/**
 * 일기: 오늘 일기 쓰기와 최근 일기.
 * Diary widget: a first row for today (its preview, or "오늘 일기 쓰기"), then
 * the latest entries. Every row opens that day in the diary (link.diaryDay).
 * Used by: widgets/index.ts.
 */

// ---------- 일기 ----------
/** Today's row and up to 14 earlier entries (future-dated ones are left out). */
function DiaryView() {
  const t = useToday();
  const { rows, loading } = useRows("diary_entries", { filters: [{ col: "date", op: "<=", value: t }], order: [["date", "desc"]], limit: 15 });
  if (loading) return null;
  const mine = rows.find((r) => r.date === t);
  // .w-diary is a size container: when the widget is narrow (a 2-column phone
  // widget) the weekday hides and the stars shrink to "★4", so the text shows.
  return (
    <div className="w-diary">
      <div className="w-row" tabIndex={0} data-go={link.diaryDay(t)}>
        {mine ? (
          <>
            <b>오늘</b>
            <span className="ellipsis grow faint">{previewOf(mine) || "내용 없음"}</span>
          </>
        ) : (
          <b className="w-link row nowrap" style={{ gap: 4 }}><Icon svg={editIcon} size={15} /> 오늘 일기 쓰기</b>
        )}
      </div>
      {rows.filter((r) => r.date !== t).map((r) => {
        const d = parseYmd(r.date);
        const stars = moodStars(r);
        return (
          <div key={r.id} className="w-row" tabIndex={0} data-go={link.diaryDay(r.date)}>
            {/* The same "M/D (요일)" as fmtDate, with the weekday in its own span. */}
            <span className="meta">{d.getMonth() + 1}/{d.getDate()}<span className="w-wd"> ({WEEKDAYS[d.getDay()]})</span></span>
            <span className="ellipsis grow">
              {stars && <><span className="w-stars">{stars}</span><span className="w-stars-n">★{stars.length}</span>{" "}</>}
              {previewOf(r) || "내용 없음"}
            </span>
          </div>
        );
      })}
    </div>
  );
}

export const diaryWidgets: WidgetDef[] = [
  { type: "diary", icon: diaryIcon, label: "일기", desc: "오늘 일기 쓰기와 최근 일기", size: [2, 2], path: () => link.diaryDay(today()), View: DiaryView },
];
