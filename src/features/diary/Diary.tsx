import { useState } from "react";
import { isDay, useLinkQuery } from "../../lib/links";
import { diaryPreview as previewOf, moodStars as stars } from "./preview";
import { parseJson } from "../../lib/json";
import { Link } from "react-router-dom";
import { db, Row } from "../../lib/api";
import { useAutosave, useKeyedLoad, useRows } from "../../lib/hooks";
import { daysBetween, fmtDate, monthSpan } from "../../lib/date";
import { LooseFiles } from "../../components/Attachments";
import { MonthGrid, PeriodNav, usePeriod, WeekColumns } from "../../components/Period";
import { confirmDialog, Empty, PageHeader, SearchBox, useDebounced } from "../../components/ui";
import { RichText, RichOwner } from "../../components/RichText";
import { richPlain } from "../../lib/rich";
import { Icon } from "../../components/Icon";
import diaryIcon from "@material-symbols/svg-400/rounded/auto_stories.svg?raw";
import editIcon from "@material-symbols/svg-400/rounded/edit.svg?raw";
import starIcon from "@material-symbols/svg-400/rounded/star.svg?raw";
import starFillIcon from "@material-symbols/svg-400/rounded/star-fill.svg?raw";

/**
 * The diary page (route "/diary"). Entries follow user-made templates
 * (설정 › 일기 템플릿): a template is a list of fields (DiaryField), and an
 * entry stores its values as one JSON object, at most one entry per date.
 *
 * Views (usePeriod, shared with other pages): day = the editor (DayEditor ->
 * Entry) beside the recent entries; week / month = previews per day. Typing in
 * the search box replaces the view with search results.
 * Flow of a day: DayEditor loads that date's entry once -> Entry keeps the
 * values in an autosave draft -> each pause writes the whole JSON back.
 *
 * Used by: app/App.tsx (route); DiaryField / parseFields also by
 * features/settings/TemplateSections.tsx (the template editor).
 */

/** One field of a diary template; `options` (for "select") is comma-separated. */
export type DiaryField = { key: string; label: string; type: "text" | "longtext" | "rating" | "number" | "checkbox" | "select"; options?: string };

/**
 * The fields of a template row (its `fields_json`), [] when missing or broken.
 * Used by: this file, features/settings/TemplateSections.tsx.
 */
export function parseFields(t?: Row | null): DiaryField[] {
  return parseJson<DiaryField[]>(t?.fields_json, []);
}

/** The entry of one date, if written (UNIQUE: at most one). Used by: Entry (save, ensureEntry), DayEditor. */
async function entryOf(date: string): Promise<Row | undefined> {
  return (await db.list("diary_entries", { filters: [{ col: "date", op: "=", value: date }], limit: 1 }))[0];
}

/**
 * One entry in a list (date, stars, one-line preview); `active` = the day shown.
 * Used by: the search results and the "최근 일기" list.
 */
function DiaryRow({ r, active, onClick }: { r: Row; active?: boolean; onClick: () => void }) {
  return (
    <div className="list-row click" onClick={onClick} style={{ background: active ? "var(--bg-hover)" : undefined, flexDirection: "column", alignItems: "flex-start", gap: 2 }}>
      <span className="small"><b>{fmtDate(r.date)}</b> {stars(r)}</span>
      <span className="faint small ellipsis" style={{ maxWidth: "100%" }}>{previewOf(r)}</span>
    </div>
  );
}

/**
 * The input for one field, by its type. `owner` / `ensureOwner` let the rich
 * text editor attach files to the entry: `ensureOwner` creates the entry first
 * when the day has none yet (a file needs a row to belong to).
 */
function FieldInput({ f, value, onChange, owner, ensureOwner }: { f: DiaryField; value: any; onChange: (v: any) => void; owner?: RichOwner; ensureOwner?: () => Promise<RichOwner> }) {
  switch (f.type) {
    case "longtext":
      return <RichText value={value ?? ""} onChange={onChange} owner={owner} ensureOwner={ensureOwner} />;
    // 1-5 stars (filled up to the rating); tapping the current star again clears it (0).
    case "rating":
      return (
        <div className="row" style={{ gap: 2 }} role="group" aria-label={f.label}>
          {[1, 2, 3, 4, 5].map((n) => {
            const on = (value ?? 0) >= n;
            return (
              <button
                key={n}
                type="button"
                // .star-btn (styles.css): faded when off, the lists' .diary-stars colour when on.
                className={`icon-btn star-btn ${on ? "on" : ""}`}
                aria-label={`${n}점`}
                aria-pressed={value === n}
                title={value === n ? "별점 지우기" : `${n}점`}
                onClick={() => onChange(value === n ? 0 : n)}
              >
                <Icon svg={on ? starFillIcon : starIcon} size={24} />
              </button>
            );
          })}
        </div>
      );
    case "number":
      return <input type="number" value={value ?? ""} onChange={(e) => onChange(e.target.value === "" ? null : Number(e.target.value))} style={{ width: 160 }} />;
    case "checkbox":
      return <input type="checkbox" checked={!!value} onChange={(e) => onChange(e.target.checked)} />;
    // One button per option; tapping the chosen one again clears it.
    case "select":
      return (
        <div className="preset-pick">
          {(f.options ?? "").split(",").map((s) => s.trim()).filter(Boolean).map((o) => (
            <button key={o} className={`preset-btn ${value === o ? "done" : ""}`} style={{ ["--c" as any]: "var(--accent)" }} onClick={() => onChange(value === o ? null : o)}>{o}</button>
          ))}
        </div>
      );
    default:
      return <input value={value ?? ""} onChange={(e) => onChange(e.target.value)} style={{ width: "100%" }} />;
  }
}

/**
 * The editor of one day's entry (`entry` undefined = not written yet; it is
 * created on the first save). The template defaults to the entry's own, else
 * the default template; switching it keeps the values (see `orphans`).
 */
function Entry({ date, entry, templates }: { date: string; entry: Row | undefined; templates: Row[] }) {
  const def = templates.find((t) => t.is_default) ?? templates[0];
  const [tid, setTid] = useState<number | undefined>(entry?.template_id ?? def?.id);
  const tpl = templates.find((t) => t.id === tid) ?? def;
  const fields = parseFields(tpl);
  const initial = parseJson<Record<string, any>>(entry?.values_json, {});
  // Every save writes the whole values object; the rating field (if any) is
  // also copied into `mood`, which lists and widgets show as stars.
  const [vals, setVals] = useAutosave<Record<string, any>>(initial, async (v) => {
    const mood = fields.find((f) => f.type === "rating");
    const row = { date, template_id: tpl?.id ?? null, values_json: JSON.stringify(v), mood: mood ? v[mood.key] ?? null : null };
    // One entry per date (UNIQUE): look it up again in case it was created meanwhile.
    const existing = entry?.id ?? (await entryOf(date))?.id;
    await db.upsert("diary_entries", existing ? { id: existing, ...row } : row);
  });
  // The entry's id once it exists (attachments need it).
  const [entryId, setEntryId] = useState<number | undefined>(entry?.id);
  // The id of this date's entry, creating it (with the current values) if needed.
  const ensureEntry = async () => {
    const id = (await entryOf(date))?.id ?? (await db.upsert("diary_entries", { date, template_id: tpl?.id ?? null, values_json: JSON.stringify(vals) })).id;
    setEntryId(id);
    return id;
  };
  // Values for fields no longer in the template stay stored and are shown read-only.
  const orphans = Object.keys(vals).filter((k) => !fields.some((f) => f.key === k) && vals[k] !== "" && vals[k] != null);

  return (
    <div>
      <div className="row" style={{ marginBottom: 14 }}>
        <span className="muted small">템플릿</span>
        <select value={tpl?.id ?? ""} onChange={(e) => setTid(Number(e.target.value))}>
          {templates.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
        </select>
        <Link to="/settings#diary" className="small">템플릿 편집</Link>
        <span className="spacer" />
        {entry && <button className="btn sm danger" onClick={async () => (await confirmDialog(`${date} 일기를 삭제할까요?`, true)) && db.remove("diary_entries", entry.id)}>삭제</button>}
      </div>
      {fields.length === 0 && <Empty>템플릿에 항목이 없습니다. 설정 › 일기 템플릿에서 항목을 추가하세요.</Empty>}
      {fields.map((f) => (
        <div key={f.key} className="section" style={{ marginTop: 18 }}>
          <div className="field-label" style={{ marginBottom: 6 }}>{f.label}</div>
          <FieldInput f={f} value={vals[f.key]} onChange={(v) => setVals((p) => ({ ...p, [f.key]: v }))} owner={entryId ? { table: "diary_entries", id: entryId } : undefined} ensureOwner={async () => ({ table: "diary_entries", id: await ensureEntry() })} />
        </div>
      ))}
      <LooseFiles ownerTable="diary_entries" ownerId={entryId} texts={fields.filter((f) => f.type === "longtext").map((f) => vals[f.key])} />
      {orphans.length > 0 && (
        <details className="section">
          <summary className="muted small">다른 템플릿으로 쓴 내용 {orphans.length}개</summary>
          {orphans.map((k) => <div key={k} className="notice" style={{ marginTop: 6, whiteSpace: "pre-wrap" }}><b>{k}</b>: {typeof vals[k] === "string" ? richPlain(vals[k]) : String(vals[k])}</div>)}
        </details>
      )}
    </div>
  );
}

/**
 * Loads `date`'s entry and shows its Entry editor. The result is tagged with
 * its date so a just-switched day never shows the previous day's entry; `key`
 * gives each date a fresh editor (and a fresh autosave draft).
 */
function DayEditor({ date, templates }: { date: string; templates: Row[] }) {
  // Loaded once per date (not on every write) so the editor is not remounted while typing.
  const loaded = useKeyedLoad(date, async () => ({ entry: await entryOf(date) }), []);
  if (templates.length === 0) return <Empty>설정 › 일기 템플릿에서 템플릿을 만들어 주세요</Empty>;
  return loaded ? <Entry key={date} date={date} entry={loaded.entry} templates={templates} /> : null;
}

/** The diary page: period navigation, search, and the day / week / month view. */
export default function Diary() {
  // The view mode and shown day (`anchor`), with openDay() to jump to a day.
  const p = usePeriod("diary", "day");
  const [q, setQ] = useState("");
  const search = useDebounced(q);
  const templates = useRows("diary_templates", { order: [["sort", "asc"], ["id", "asc"]] });
  // Month view shows a 6-week grid (42 days), so load all the days in it.
  const [from, to] = p.mode === "month" ? monthSpan(p.anchor) : p.range;
  const inRange = useRows("diary_entries", { filters: [{ col: "date", op: ">=", value: from }, { col: "date", op: "<=", value: to }], order: [["date", "asc"]], limit: 100 });
  // The side list in day view, and the search results while searching.
  const recent = useRows("diary_entries", { search, order: [["date", "desc"]], limit: 60 });
  const byDate = new Map(inRange.rows.map((r) => [r.date, r]));
  // link.diaryDay(d) ("#/diary?date=<day>", a home widget) opens that day to read or write.
  useLinkQuery("/diary", (q) => {
    const d = q.get("date");
    if (!isDay(d)) return false;
    setQ("");
    p.openDay(d);
  });

  return (
    <div>
      <PageHeader title="일기" icon={<Icon svg={diaryIcon} />} actions={<SearchBox value={q} onChange={setQ} placeholder="일기 검색" />} />
      <PeriodNav p={p} />
      {search ? (
        <div className="list">
          {recent.rows.map((r) => <DiaryRow key={r.id} r={r} onClick={() => { setQ(""); p.openDay(r.date); }} />)}
          {recent.rows.length === 0 && <Empty>찾는 일기가 없습니다</Empty>}
        </div>
      ) : p.mode === "day" ? (
        <div className="split">
          <DayEditor date={p.anchor} templates={templates.rows} />
          <div>
            <div className="section-title">최근 일기</div>
            <div className="list">
              {recent.rows.map((r) => <DiaryRow key={r.id} r={r} active={r.date === p.anchor} onClick={() => p.setAnchor(r.date)} />)}
              {recent.rows.length === 0 && <Empty>아직 일기가 없습니다</Empty>}
            </div>
          </div>
        </div>
      ) : p.mode === "week" ? (
        <WeekColumns
          days={daysBetween(from, to)}
          onPick={p.openDay}
          render={(d) => {
            const r = byDate.get(d);
            return r ? (
              <div className="click" onClick={() => p.openDay(d)}>
                {stars(r) && <div className="diary-stars">{stars(r)}</div>}
                <div className="small diary-preview">{previewOf(r) || <span className="faint">내용 없음</span>}</div>
              </div>
            ) : (
              <button className="btn sm ghost faint" onClick={() => p.openDay(d)}><Icon svg={editIcon} /> 쓰기</button>
            );
          }}
        />
      ) : (
        <MonthGrid
          anchor={p.anchor}
          onPick={p.openDay}
          render={(d) => {
            const r = byDate.get(d);
            return r ? (
              <>
                {stars(r) && <span className="diary-stars small">{stars(r)}</span>}
                <span className="cal-ev">{previewOf(r) || "일기"}</span>
              </>
            ) : null;
          }}
        />
      )}
    </div>
  );
}
