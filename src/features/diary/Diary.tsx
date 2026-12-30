import { memo, useEffect, useRef, useState } from "react";
import { isDay, useLinkQuery } from "../../lib/links";
import { diaryPreview as previewOf, moodStars as stars } from "./preview";
import { entryStars, entryValues, otherValues, textValues, splitEntry, starsSlotTaken, switchedValues, bodyHolds, isArchived, templateText, valueText, withStarsCopy } from "./template";
import { flushSync } from "react-dom";
import { useTemplateRepair } from "./repair";
import { useNavigate } from "react-router-dom";
import { db, Row } from "../../lib/api";
import { userWrite } from "../../lib/failedWrites";
import { flushAllSaves, useAutosave, useKeyedLoad, useMediaQuery, useRows } from "../../lib/hooks";
import { daysBetween, fmtDate, monthSpan, relTs } from "../../lib/date";
import { LooseFiles } from "../../components/Attachments";
import { MonthGrid, PeriodNav, usePeriod, WeekColumns } from "../../components/Period";
import { ChoiceMenu } from "../../components/MultiFilter";
import { confirmDialog, Empty, PageHeader, pressable, SearchBox, toast, useDebounced } from "../../components/ui";
import { RichText, type RichHandle } from "../../components/RichText";
import { appendRich, richPlain } from "../../lib/rich";
import { Icon } from "../../components/Icon";
import diaryIcon from "@material-symbols/svg-400/rounded/auto_stories.svg?raw";
import editIcon from "@material-symbols/svg-400/rounded/edit.svg?raw";
import deleteIcon from "@material-symbols/svg-400/rounded/delete.svg?raw";
import starIcon from "@material-symbols/svg-400/rounded/star.svg?raw";
import starFillIcon from "@material-symbols/svg-400/rounded/star-fill.svg?raw";

/**
 * The diary page (route "/diary"). One entry per date: stars and one rich
 * text (like a memo, with checkboxes, toggles, headings, files). A template
 * (설정 › 일기 템플릿) is a text a new day starts from; see ./template for
 * how both are stored.
 *
 * Views (usePeriod, shared with other pages): day = the editor (DayEditor ->
 * Entry) beside the recent entries; week / month = previews per day. Typing in
 * the search box replaces the view with search results.
 * Flow of a day: DayEditor loads that date's entry once -> Entry keeps text
 * and stars in an autosave draft -> each pause writes them back.
 *
 * Used by: app/App.tsx (route).
 */

/** The entry of one date, if written (UNIQUE: at most one). Used by: Entry (save, ensureEntry), DayEditor. */
async function entryOf(date: string): Promise<Row | undefined> {
  return (await db.list("diary_entries", { filters: [{ col: "date", op: "=", value: date }], limit: 1 }))[0];
}

/** The texts of a DiaryRow, worked out again only when the entry changed: typing redraws all rows, and each text is parsed from JSON. */
const DiaryRowText = memo(({ date, mood, values_json }: { date: string; mood: number | null; values_json: string }) => {
  const r = { date, mood, values_json } as unknown as Row;
  return (
    <>
      <span className="small"><b>{fmtDate(date)}</b> {stars(r)}</span>
      <span className="faint small ellipsis" style={{ maxWidth: "100%" }}>{previewOf(r)}</span>
    </>
  );
});

/**
 * One entry in a list (date, stars, one-line preview); `active` = the day shown.
 * Used by: the search results and the "최근 일기" list.
 */
function DiaryRow({ r, active, onClick }: { r: Row; active?: boolean; onClick: () => void }) {
  return (
    <div className="list-row click" {...pressable(onClick)} aria-current={active ? "date" : undefined} style={{ background: active ? "var(--bg-hover)" : undefined, flexDirection: "column", alignItems: "flex-start", gap: 2 }}>
      <DiaryRowText date={r.date} mood={r.mood} values_json={r.values_json} />
    </div>
  );
}

/** 1-5 stars (filled up to the rating); tapping the current star again clears it (null). */
function Stars({ value, onChange }: { value: number | null; onChange: (v: number | null) => void }) {
  return (
    <div className="row" style={{ gap: 2 }} role="group" aria-label="별점">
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
            onClick={() => onChange(value === n ? null : n)}
          >
            <Icon svg={on ? starFillIcon : starIcon} size={24} />
          </button>
        );
      })}
    </div>
  );
}

/** What the day editor edits: the text and the stars. */
type Draft = { body: string; mood: number | null };

/**
 * The editor of one day's entry (`entry` undefined = not written yet; it is
 * created on the first save). A day not written yet starts from template
 * `pick` (null = blank page); choosing another template there just starts
 * over from it (`onPick`, the parent remounts this). Once written, choosing a
 * template fills an empty text, or adds the template under the text after
 * asking - it never replaces what was written.
 * `onDeleted` asks the parent to load the day again after 삭제.
 */
function Entry({ date, entry, templates, pick, onPick, onDeleted }: { date: string; entry: Row | undefined; templates: Row[]; pick: number | null; onPick: (id: number | null) => void; onDeleted: () => void }) {
  // A day not written yet: the template text, read once (a template edited
  // meanwhile must not replace what is shown).
  const [blank] = useState<Draft>(() => ({ body: templateText(templates.find((t) => t.id === pick)), mood: null }));
  // The values other than text and stars (see otherValues) the text took in
  // when this editor opened: an older entry's fields, shown under its text.
  // Saves drop them, as the text holds them now. Any added or changed later
  // (an older app on another device) stay in the entry and are shown apart
  // (splitEntry) until put in the text with 본문에 붙이기.
  const shown = useRef<Record<string, unknown>>(textValues(entry, templates));
  // Keys a save of ours dropped from the entry (the text holds them), with
  // when: in a row read after that, such a key was written again (an older
  // app) and is new, even with the same value. A row read before (the entry
  // prop is not reloaded after our own saves) still has them all. Rows are
  // numbered in the order this editor first sees them; one never seen (just
  // read for a save) counts as newest.
  const order = useRef({ n: 0, of: new WeakMap<Row, number>() });
  if (entry && !order.current.of.has(entry)) order.current.of.set(entry, ++order.current.n);
  const dropped = useRef(new Map<string, number>());
  const shownFor = (r: Row, s = shown.current) => {
    const seenAt = order.current.of.get(r) ?? Infinity;
    return Object.fromEntries(Object.entries(s).filter(([k]) => !dropped.current.has(k) || seenAt <= dropped.current.get(k)!));
  };
  const split = entry ? splitEntry(entry, shownFor(entry), templates) : null;
  // A written day: its stored content, live, so a change synced in is taken
  // (useAutosave adopts it when nothing is being typed, and keeps the part
  // not edited here when something is).
  // The newest content a reload gave, kept when a later reload finds the
  // entry gone (deleted on another device): the text stays on screen and the
  // next edit writes it as a new entry, instead of the template replacing it.
  // Taken only when a reload brings an entry (not when 본문에 붙이기 changes
  // `shown`): the prop is not reloaded after this editor's own saves, so
  // reading it again then would hand the autosave the stars and text from
  // before them, and its merge would put those back.
  const lastStored = useRef<Draft | null>(null);
  const storedFrom = useRef<Row | undefined>(undefined);
  if (entry && split && entry !== storedFrom.current) {
    storedFrom.current = entry;
    lastStored.current = { body: split.text, mood: entryStars(entry) };
  }
  const value: Draft = lastStored.current ?? blank;
  const [tid, setTid] = useState<number | null>(entry ? entry.template_id ?? null : pick);
  // Newest template id and entry id for the save below (it may run after a re-render).
  const tidRef = useRef(tid);
  const idRef = useRef<number | undefined>(entry?.id);
  // The entry's id once it exists (attachments and 삭제 need it).
  const [entryId, setEntryId] = useState<number | undefined>(entry?.id);
  // `other` = values kept from the stored row, written with template `from`.
  const row = (v: Draft, other: Record<string, unknown> = {}, from: unknown = tidRef.current) => {
    // An older app reads the stars of an older-form template from its own star field.
    const kept = withStarsCopy(other, tidRef.current, v.mood, from, templates);
    return { date, template_id: tidRef.current, values_json: entryValues(v.body, v.mood, kept), mood: v.mood };
  };
  const remember = (id: number | undefined) => {
    idRef.current = id;
    setEntryId(id);
    return id;
  };
  // The day's entry as a reload found it: the one this editor made, the one a
  // sync merge kept (two devices wrote the same day; one id survives), or none
  // when it was deleted elsewhere (only once a reload had shown it).
  const hadEntry = useRef(!!entry);
  useEffect(() => {
    if (entry?.id && entry.id !== idRef.current) remember(entry.id);
    if (entry) hadEntry.current = true;
    else if (hadEntry.current) remember(undefined);
  }, [entry?.id]); // eslint-disable-line react-hooks/exhaustive-deps
  // Whether the last save failed (useAutosave only shows the error and does
  // not try again): the template switch saves the draft again first.
  const failed = useRef(false);
  const [savedAt, setSavedAt] = useState<number | undefined>(entry?.updated_at);
  const nav = useNavigate();
  const saveDraft = async (v: Draft) => {
    try {
      // Which values the text holds, as of this save (본문에 붙이기 may add some meanwhile).
      const had = shown.current;
      // One entry per date (UNIQUE): look it up again - created, merged or deleted meanwhile.
      const stored = await entryOf(date);
      // No row now: none yet, or deleted elsewhere - (re)create it with this text.
      // Otherwise keep the values the text does not hold, as they are.
      const keep = stored ? splitEntry(stored, shownFor(stored, had), templates).late : undefined;
      const saved = await db.upsert("diary_entries", stored ? { id: stored.id, ...row(v, keep, stored.template_id) } : row(v));
      if (saved) {
        remember(saved.id);
        setSavedAt(saved.updated_at);
        for (const k of Object.keys(had)) if (!keep || !(k in keep)) dropped.current.set(k, order.current.n);
      }
      failed.current = false;
    } catch (e) {
      failed.current = true;
      throw e;
    }
  };
  const [d, setD, flushDraft] = useAutosave<Draft>(value, saveDraft);
  // Whether anything was typed or rated here (a blank day not touched yet just restarts from another template).
  const [touched, setTouched] = useState(false);
  const edit = (p: Partial<Draft>) => {
    setTouched(true);
    setD((x) => ({ ...x, ...p }));
  };
  // The live editor, once loaded (see RichHandle).
  const [editor, setEditor] = useState<RichHandle | null>(null);
  // 본문에 붙이기: puts the values shown apart at the end of the text; the next
  // save drops them from the entry. Done in the live editor, not by replacing
  // the draft: a focused editor skips outside changes, and an outside change
  // could be undone - either way the text would be saved without them after
  // they were dropped. The editor reports the change like typing (-> save).
  const absorb = () => {
    if (!split?.pending || !editor) return;
    const late = split.late;
    editor.append(split.pending);
    shown.current = { ...shown.current, ...late };
    for (const k of Object.keys(late)) dropped.current.delete(k);
  };
  // The id of this date's entry, creating it (with the current content) if needed.
  const ensureEntry = async () => {
    const id = (await entryOf(date))?.id ?? (await db.upsert("diary_entries", row(d)))?.id;
    if (!id) throw new Error("일기를 저장하지 못해 파일을 넣지 못했습니다");
    remember(id);
    return id;
  };

  // The templates to pick from: not the archived ones (deleted, kept only so
  // the days written with them show as they did; see template.ts isArchived).
  const offered = templates.filter((t) => !isArchived(t));
  const choose = (id: number | null) => userWrite("diary-template" + date, () => switchTo(id));
  const switchTo = async (id: number | null) => {
    const t = templates.find((x) => x.id === id);
    // Restart only a day whose text never came from an entry (one deleted
    // elsewhere keeps its text on screen; the parent would not remount it).
    if (!entryId && !touched && !hadEntry.current) return onPick(id);
    const add = templateText(t);
    if (add && d.body.trim() && !(await confirmDialog(`'${t?.name}' 템플릿을 지금 쓴 내용 아래에 붙일까요?`))) return;
    // Puts text under what was written: into the live editor when it is
    // there (see absorb), else into the draft it will open with. flushSync:
    // the draft holds it before the save below is forced.
    const put = (more: string) => flushSync(() => (editor ? editor.append(more) : edit({ body: d.body.trim() ? appendRich(d.body, more) : more })));
    if (!idRef.current) {
      // Not stored yet: nothing to move; the first save stores the template.
      tidRef.current = id;
      setTid(id);
      if (add) put(add);
      return;
    }
    // Text typed just before is saved first (and a save under way finishes):
    // written after the read below, it would be overwritten with that row.
    await flushAllSaves();
    // That save failed (or an earlier one): save the draft again, or stop -
    // the switch must not go ahead with the newest edits unsaved. Through
    // the autosave, so it knows they are stored (else it would keep them as
    // pending and later write this text over a newer synced one).
    if (failed.current) {
      await Promise.resolve(flushDraft()).catch(() => undefined);
      if (failed.current) throw new Error("일기를 저장하지 못해 템플릿을 바꾸지 않았습니다");
    }
    const stored = await entryOf(date);
    // A value in the way of the new template's stars copy (see
    // starsSlotTaken): its key is taken over, so its text goes under the
    // stored text in that same write - unless the stored text holds it.
    const moved = stored ? starsSlotTaken(stored, id, templates) : null;
    const movedText = stored && moved && !bodyHolds(stored, valueText(stored, moved, templates)) ? valueText(stored, moved, templates) : "";
    if (stored) {
      // One write: the template, its stars copy and the moved value's text
      // (text and stars being edited go through the autosave, which merges
      // them with changes synced in). If it fails nothing changed, and the
      // template can just be chosen again.
      try {
        await db.upsert("diary_entries", { id: stored.id, template_id: id, values_json: switchedValues(stored, id, templates, moved, movedText) });
      } catch (e) {
        return toast(`템플릿을 바꾸지 못했습니다: ${e}`, "error");
      }
    }
    // On screen: the moved value under the text (unless the screen has it
    // from when the day was opened), then the template's text.
    const onScreen = moved && stored && moved in splitEntry(stored, shownFor(stored), templates).late ? movedText : "";
    // The moved value is in the text now: not offered apart again (the entry
    // shown is not reloaded after this write) - as 본문에 붙이기 does.
    if (stored && moved) {
      shown.current = { ...shown.current, [moved]: otherValues(stored)[moved] };
      dropped.current.delete(moved);
    }
    tidRef.current = id;
    setTid(id);
    const more = [onScreen, add].filter(Boolean).reduce((a, b) => appendRich(a, b), "");
    if (more) put(more);
  };

  return (
    <div>
      {/* One line on every width: the text starts right under it. A long template name is cut in the button. */}
      <div className="row nowrap diary-tpl" style={{ marginBottom: 10 }}>
        <Stars value={d.mood} onChange={(mood) => edit({ mood })} />
        {/* Not a <select>: there an arrow key alone would already pick "템플릿 편집…" and leave the page. */}
        <ChoiceMenu
          wide
          label="템플릿"
          value={offered.some((t) => t.id === tid) ? String(tid) : ""}
          items={[["", "빈 페이지"], ...offered.map((t) => [String(t.id), t.name || "이름 없는 템플릿"] as const), ["edit", "템플릿 편집…"]]}
          onChange={(v) => (v === "edit" ? nav("/settings#diary") : choose(v ? Number(v) : null))}
        />
        {/* Its place is kept before the entry exists: the first save happens while typing. */}
        <button
          className="icon-btn danger"
          aria-label="일기 삭제"
          title="일기 삭제"
          style={{ visibility: entryId ? undefined : "hidden" }}
          disabled={!entryId}
          onClick={async () => {
            if (!entryId || !(await confirmDialog(`${date} 일기를 삭제할까요?`, true))) return;
            await db.remove("diary_entries", entryId);
            onDeleted();
          }}
        >
          <Icon svg={deleteIcon} size={20} />
        </button>
      </div>
      <RichText
        handle={setEditor}
        value={d.body}
        onChange={(body) => edit({ body })}
        placeholder="오늘 있었던 일을 적어 보세요"
        owner={entryId ? { table: "diary_entries", id: entryId } : undefined}
        ensureOwner={async () => ({ table: "diary_entries", id: await ensureEntry() })}
        toolbar
      />
      {/* Always a line, so nothing moves at the first save. */}
      <div className="faint small" style={{ marginTop: 6 }}>{entryId && savedAt ? `자동 저장됨 · ${relTs(savedAt)}` : "적으면 자동으로 저장됩니다"}</div>
      {/* Under the text: it comes with a sync and goes with 본문에 붙이기, and must not move the text being written. */}
      {split?.pending && (
        <div className="card" style={{ marginTop: 10, padding: 10 }}>
          <div className="row" style={{ marginBottom: 6 }}>
            <span className="muted small">다른 기기(이전 버전 앱)에서 이 날에 추가한 내용</span>
            <span className="spacer" />
            <button className="btn sm" onClick={absorb} disabled={!editor}>본문에 붙이기</button>
          </div>
          <div className="small" style={{ whiteSpace: "pre-wrap" }}>{richPlain(split.pending)}</div>
        </div>
      )}
      <LooseFiles ownerTable="diary_entries" ownerId={entryId} texts={[d.body]} />
    </div>
  );
}

/**
 * Loads `date`'s entry and shows its Entry editor. The result is tagged with
 * its date so a just-switched day never shows the previous day's entry; `key`
 * gives each date (and each template a blank day restarts from) a fresh
 * editor and autosave draft. Waits for the templates, as a blank day starts
 * from the default one. While it waits nothing is shown (never the previous
 * day), but the editor's place keeps its height, so what is below stays put.
 */
function DayEditor({ date, templates, ready }: { date: string; templates: Row[]; ready: boolean }) {
  // Bumped after 삭제, to load the day again.
  const [gen, setGen] = useState(0);
  // Loaded once per date (not on every write) so the editor is not remounted while typing.
  const loaded = useKeyedLoad(`${date}#${gen}`, async () => ({ entry: await entryOf(date) }), []);
  // The template a blank day starts from: the one picked for this date, else
  // the default as it was when the date was opened (fixed, so a template change
  // synced in while typing does not remount the editor).
  const [picked, setPicked] = useState<{ date: string; id: number | null } | null>(null);
  const opened = useRef<{ date: string; id: number | null } | null>(null);
  if (ready && opened.current?.date !== date) {
    const offered = templates.filter((t) => !isArchived(t));
    opened.current = { date, id: (offered.find((t) => t.is_default) ?? offered[0])?.id ?? null };
  }
  const pick = picked?.date === date ? picked.id : opened.current?.id ?? null;
  // Whether the day was written when it was first loaded. Kept, not re-read:
  // a reload (a sync refreshes every view) that finds the entry this editor
  // just created must not remount the editor while typing - the entry then
  // only arrives as a prop.
  const first = useRef<{ at: string; written: boolean } | null>(null);
  const at = `${date}#${gen}`;
  if (loaded && first.current?.at !== at) first.current = { at, written: !!loaded.entry };
  const waiting = !loaded || !ready;
  // Measured in the render that takes the previous day away: it is still on the page then.
  const box = useRef<HTMLDivElement>(null);
  const height = useRef<number | null>(null);
  if (!waiting) height.current = null;
  else if (height.current === null && box.current) height.current = box.current.offsetHeight;
  return (
    <div ref={box} style={{ minHeight: waiting ? height.current ?? "60vh" : undefined }}>
      {!waiting && (
        <Entry
          key={`${at}#${first.current?.written ? "entry" : pick}`}
          date={date}
          entry={loaded.entry}
          templates={templates}
          pick={pick}
          onPick={(id) => setPicked({ date, id })}
          onDeleted={() => setGen((g) => g + 1)}
        />
      )}
    </div>
  );
}

/** The most search results shown (the newest ones; a line says so when there are that many). */
const FOUND_MAX = 1000;

/** The diary page: period navigation, search, and the day / week / month view. */
export default function Diary() {
  // The view mode and shown day (`anchor`), with openDay() to jump to a day.
  const p = usePeriod("diary", "day");
  // Phone layout (styles.css switches at 760px): the recent entries are below the editor.
  const narrow = useMediaQuery("(max-width: 760px)");
  const [q, setQ] = useState("");
  const search = useDebounced(q);
  const templates = useRows("diary_templates", { order: [["sort", "asc"], ["id", "asc"]] });
  useTemplateRepair(templates.rows);
  // Month view shows whole weeks, so load all the days in them.
  const [from, to] = p.mode === "month" ? monthSpan(p.anchor) : p.range;
  const inRange = useRows("diary_entries", { filters: [{ col: "date", op: ">=", value: from }, { col: "date", op: "<=", value: to }], order: [["date", "asc"]], limit: 100 });
  // The side list in day view, and the search results while searching.
  const recent = useRows("diary_entries", { search, order: [["date", "desc"]], limit: search ? FOUND_MAX : 60 });
  // What is drawn. The previous week or month stays (not usable) until the entries of a new
  // one are read, instead of boxes that empty and refill. The day view reads its own entry
  // (DayEditor), so it follows at once.
  const drawn = useRef<{ mode: typeof p.mode; anchor: string; from: string; to: string; rows: Row[] } | null>(null);
  if (p.mode === "day" || inRange.fresh || (!inRange.loading && !drawn.current)) drawn.current = { mode: p.mode, anchor: p.anchor, from, to, rows: inRange.rows };
  const v = drawn.current;
  // The search whose results `recent` holds: the results come and go with their rows.
  const found = useRef("");
  if (recent.fresh) found.current = search;
  const byDate = new Map(v?.rows.map((r) => [r.date, r]));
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
      {found.current ? (
        <>
          <div className="list">
            {recent.rows.map((r) => <DiaryRow key={r.id} r={r} onClick={() => { setQ(""); p.openDay(r.date); }} />)}
            {recent.rows.length === 0 && <Empty>찾는 일기가 없습니다</Empty>}
          </div>
          {recent.rows.length >= FOUND_MAX && <div className="faint small" style={{ marginTop: 10 }}>최근 {FOUND_MAX}개만 보여 줍니다</div>}
        </>
      ) : !v ? null : v.mode === "day" ? (
        // inert: kept only until the week or month chosen now is read.
        <div className="split" inert={p.mode !== "day"}>
          <DayEditor date={v.anchor} templates={templates.rows} ready={!templates.loading} />
          <div>
            <div className="section-title">최근 일기</div>
            {/* On a phone openDay also goes to the top, where the pressed day opens. */}
            <div className="list diary-recent">
              {recent.rows.map((r) => <DiaryRow key={r.id} r={r} active={r.date === p.anchor} onClick={() => (narrow ? p.openDay : p.setAnchor)(r.date)} />)}
              {!recent.loading && recent.rows.length === 0 && <Empty>아직 일기가 없습니다</Empty>}
            </div>
          </div>
        </div>
      ) : v.mode === "week" ? (
        <div inert={!inRange.fresh}>
          <WeekColumns
            days={daysBetween(v.from, v.to)}
            onPick={p.openDay}
            render={(d) => {
              const r = byDate.get(d);
              return r ? (
                <div className="click" {...pressable(() => p.openDay(d))}>
                  {stars(r) && <div className="diary-stars">{stars(r)}</div>}
                  <div className="small diary-preview">{previewOf(r) || <span className="faint">내용 없음</span>}</div>
                </div>
              ) : (
                <button className="btn sm ghost faint" onClick={() => p.openDay(d)}><Icon svg={editIcon} /> 쓰기</button>
              );
            }}
          />
        </div>
      ) : (
        // .diary-month scopes the phone cell rules (two-line preview, short stars) to the diary; the calendar shares MonthGrid.
        <div className="diary-month" inert={!inRange.fresh}>
          <MonthGrid
            anchor={v.anchor}
            onPick={p.openDay}
            render={(d) => {
              const r = byDate.get(d);
              return r ? (
                <>
                  {stars(r) && (
                    <span className="diary-stars small">
                      <span className="stars-long">{stars(r)}</span>
                      <span className="stars-short">★{entryStars(r)}</span>
                    </span>
                  )}
                  <span className="cal-ev">{previewOf(r) || "일기"}</span>
                </>
              ) : null;
            }}
          />
        </div>
      )}
    </div>
  );
}
