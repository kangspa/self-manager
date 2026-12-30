import { richPlain } from "../../lib/rich";
import { useEffect, useRef, useState } from "react";
import { useLocation, useNavigate, useParams } from "react-router-dom";
import { api, db, Row, settleDb } from "../../lib/api";
import { missingWrite } from "../../lib/failedWrites";
import { flushAllSaves, savesFailed, useAutosave, useLoad, useOptions, useRows } from "../../lib/hooks";
import { usePref } from "../../lib/uiPrefs";
import { addDays, isoWeek, mmdd, parseYmd, quarterKey, today, weekRange, ym, ymd } from "../../lib/date";
import { LooseFiles } from "../../components/Attachments";
import { confirmDialog, Empty, Field, Fold, OptionSelect, PageHeader, Tabs } from "../../components/ui";
import { DayBox } from "../../components/DayBox";
import { RichText } from "../../components/RichText";
import { Icon } from "../../components/Icon";
import flagIcon from "@material-symbols/svg-400/rounded/flag.svg?raw";
import backIcon from "@material-symbols/svg-400/rounded/arrow_back.svg?raw";
import deleteIcon from "@material-symbols/svg-400/rounded/delete.svg?raw";
import foldedIcon from "@material-symbols/svg-400/rounded/chevron_right.svg?raw";
import openIcon from "@material-symbols/svg-400/rounded/keyboard_arrow_down.svg?raw";

/**
 * One goal's page (route /goals/<id>, opened from Goals or link.goal).
 *
 * Header (PageHeader): "목표" (the name itself is the title input below), "목표 목록" (back) and delete.
 * Top: title, status, category, dates, one-line summary and rich body.
 * Text fields autosave; the selects and dates are written at once.
 * "기간별 기록": a note per quarter, month or ISO week inside the goal's
 * date range (the `goal_notes` table, one row per goal + period type + period
 * key). Without a start date there are no periods to write in; notes written
 * before (the date was removed or moved) still show. Past and current periods
 * are listed newest first; future ones are folded. A period's note row is
 * created on first typing.
 * Last: the goal's loose files. They load later and go when the last one is
 * put into the text, so nothing may stand below them.
 */

/** Period type of a note; the chosen tab is the synced pref "goal-ptype". */
type PT = "quarter" | "month" | "week";

/** Starter text the "템플릿 넣기" button puts into an empty period note. */
const TEMPLATES: Record<PT, string> = {
  quarter: "### 이번 분기 목표\n- \n\n### 핵심 결과\n- \n\n### 회고\n- 잘한 점: \n- 아쉬운 점: \n",
  month: "### 이번 달 할 일\n- \n\n### 진행 상황\n- \n\n### 다음 달로 넘길 것\n- \n",
  week: "### 이번 주 할 일\n- \n\n### 한 일\n- \n\n### 메모\n- \n",
};

/** How a period key (see periodKeys) reads on screen. */
function periodName(type: PT, key: string) {
  const year = key.slice(0, 4);
  if (type === "month") return `${year}년 ${Number(key.slice(5))}월`;
  if (type === "quarter") return `${year}년 ${key.slice(6)}분기`;
  // ISO week 1 is the week with January 4th; its days follow from there.
  const [s, e] = weekRange(addDays(`${year}-01-04`, (Number(key.slice(6)) - 1) * 7), 1);
  return `${key.slice(5)} · ${mmdd(s)}~${mmdd(e)}`;
}

/**
 * Every period key from `start` to `end` (no end: to the end of this year),
 * oldest first; none without a start date. Keys: "YYYY-Www" (isoWeek),
 * "YYYY-MM" or quarterKey's "YYYY-Qn". Capped at 260 weeks / 120 months or
 * quarters so a far-off end date cannot build an endless list; in a long goal
 * the far past is left out, never the present (what was written there still shows).
 */
function periodKeys(type: PT, start?: string | null, end?: string | null): string[] {
  if (!start) return [];
  const a = start;
  const t = today();
  // An end that does not fit counts as the end of the start's year.
  const b = end ? (end > a ? end : `${a.slice(0, 4)}-12-31`) : `${(t > a ? t : a).slice(0, 4)}-12-31`;
  // How far before today (or before the end, if that is earlier) the list may begin.
  const from = addDays(t < b ? t : b, type === "week" ? -207 * 7 : (type === "month" ? -9 : -27) * 365);
  const first = a > from ? a : from;
  const out: string[] = [];
  if (type === "week") {
    // Monday-start weeks (the `1`) to match ISO week keys, whatever the user's week start.
    let d = weekRange(first, 1)[0];
    while (d <= b && out.length < 260) {
      out.push(isoWeek(d));
      d = addDays(d, 7);
    }
  } else {
    // Step month by month; for quarters three months share a key, kept once.
    const d = parseYmd(first);
    d.setDate(1);
    while (ymd(d) <= b && out.length < 120) {
      const k = type === "month" ? ym(d) : quarterKey(ymd(d));
      if (out[out.length - 1] !== k) out.push(k);
      d.setMonth(d.getMonth() + 1);
    }
  }
  return out;
}

/** Today's period key, in the same format as periodKeys. */
function currentKey(type: PT) {
  const t = today();
  return type === "week" ? isoWeek(t) : type === "month" ? t.slice(0, 7) : quarterKey(t);
}

/**
 * One foldable period card with its rich-text note. `note` is the existing
 * goal_notes row, if any; it starts open for the current period or when it has
 * text. The row is created lazily: by the first autosave, or by ensureNote when
 * a file is attached before anything was typed.
 * The editor is only made once the card comes near the screen (a goal kept for a year has some
 * fifty written weeks); until then the plain text stands in its place, as while RichText loads.
 */
function PeriodNote({ goalId, type, pkey, label, note, isCurrent }: { goalId: number; type: PT; pkey: string; label: string; note?: Row; isCurrent: boolean }) {
  const [open, setOpen] = useState(isCurrent || !!note?.body);
  const card = useRef<HTMLDivElement>(null);
  const [near, setNear] = useState(isCurrent || typeof IntersectionObserver === "undefined");
  useEffect(() => {
    if (near || !card.current) return;
    // The page scrolls inside .content: with the window as root the margin would do nothing.
    const io = new IntersectionObserver((es) => es.some((e) => e.isIntersecting) && setNear(true), { root: card.current.closest(".content"), rootMargin: "600px 0px" });
    io.observe(card.current);
    return () => io.disconnect();
  }, [near]);
  // goal_notes has UNIQUE(goal_id, period_type, period_key): at most one row per period.
  const findNote = async () => (await db.list("goal_notes", { filters: [{ col: "goal_id", op: "=", value: goalId }, { col: "period_type", op: "=", value: type }, { col: "period_key", op: "=", value: pkey }], limit: 1 }))[0];
  const [body, setBody] = useAutosave(note?.body ?? "", async (v) => {
    // Update the existing row or create it.
    const existing = note?.id ? note : await findNote();
    await db.upsert("goal_notes", existing ? { id: existing.id, body: v } : { goal_id: goalId, period_type: type, period_key: pkey, body: v });
  });
  // A file put into a period with no note yet creates the note first.
  const ensureNote = async () => {
    const row = (await findNote()) ?? (await db.upsert("goal_notes", { goal_id: goalId, period_type: type, period_key: pkey, body }));
    return { table: "goal_notes" as const, id: row.id as number };
  };
  return (
    // onFocus: the keyboard can reach a card before it is near.
    <div ref={card} className="card" onFocus={() => setNear(true)} style={{ marginBottom: 8, borderColor: isCurrent ? "var(--accent)" : undefined }}>
      {/* The fold head is a real button (keyboard, aria-expanded); "템플릿 넣기" sits beside it, since a button cannot hold a button. */}
      <div className="row nowrap">
        <button type="button" className="row-btn grow" aria-expanded={open} onClick={() => { setNear(true); setOpen(!open); }} style={{ display: "flex", alignItems: "center", gap: 8, minHeight: 30 }}>
          <Icon svg={open ? openIcon : foldedIcon} size={20} />
          <b style={{ flexShrink: 0 }}>{label}</b>
          {isCurrent && <span className="badge ok">현재</span>}
          {/* Folded: a one-line plain-text preview (markdown marks and line breaks flattened). */}
          {!open && body && <span className="faint small ellipsis grow">{richPlain(body).replace(/[#\-\n]+/g, " ").trim()}</span>}
        </button>
        {/* Always there, only not shown: the row keeps its height and the head its width when it comes and goes. */}
        <button className="btn sm" style={{ visibility: open && !body ? undefined : "hidden" }} onClick={() => { setNear(true); setBody(TEMPLATES[type]); }}>템플릿 넣기</button>
      </div>
      {open && !near && <div className="rich rich-loading">{richPlain(body)}</div>}
      {open && near && <RichText value={body} onChange={setBody} placeholder="이 기간의 계획, 진행, 회고를 적어 보세요" owner={note?.id ? { table: "goal_notes", id: note.id } : undefined} ensureOwner={ensureNote} />}
    </div>
  );
}

/**
 * Removes a goal just made with "새 목표" and left untouched (as an empty new memo is): `made` = its change time
 * when it was made. Any edit since, a status or a day too, keeps it, and so does a note or a file. While an edit
 * could not be stored (the row then looks untouched) nothing is removed.
 */
async function dropIfUntouched(gid: number, made: number) {
  await flushAllSaves();
  await settleDb();
  if (savesFailed() || missingWrite() !== null) return;
  const g = await db.get("goals", gid);
  if (g?.updated_at !== made) return;
  const notes = await db.list("goal_notes", { filters: [{ col: "goal_id", op: "=", value: gid }], limit: 1 });
  if (notes.length === 0 && (await api.attList("goals", gid)).length === 0) await db.remove("goals", gid);
}

/** The goal page; the goal id comes from the address (/goals/:id). */
export default function GoalDetail() {
  const { id } = useParams();
  const gid = Number(id);
  const nav = useNavigate();
  const status = useOptions("goal.status");
  const cat = useOptions("goal.category");
  // Wrapped in { goal } so "still loading" (data null) and "no such goal" (goal null) differ.
  const { data } = useLoad(() => db.get("goals", gid).then((goal) => ({ goal })), [gid], ["goals"]);
  const goal = data?.goal;
  const [savedPt, setPtype] = usePref("goal-ptype");
  const ptype = (savedPt as PT) || "month";
  const notes = useRows("goal_notes", { filters: [{ col: "goal_id", op: "=", value: gid }] });
  // Periods whose note had text while this page was open ("goal|type|key"): one
  // outside the date range must not vanish under the cursor when it is emptied.
  const written = useRef(new Set<string>());
  // Title, summary and body autosave as one set; the buffer picks up the loaded
  // goal once it arrives (useAutosave follows its outside value).
  const [d, setD] = useAutosave({ title: goal?.title ?? "", summary: goal?.summary ?? "", body: goal?.body ?? "" }, (v) => db.upsert("goals", { id: gid, ...v }));

  // Checked a moment after leaving: React's development mode also leaves and comes back at once.
  const made = (useLocation().state as { made?: number } | null)?.made;
  const here = useRef(false);
  useEffect(() => {
    here.current = true;
    return () => {
      here.current = false;
      if (made) setTimeout(() => { if (!here.current) dropIfUntouched(gid, made).catch(() => {}); }, 0);
    };
  }, [made, gid]);

  // (These returns come after every hook call, as React requires.)
  if (data === null) return <Empty>불러오는 중…</Empty>;
  if (!goal) return <Empty>목표를 찾을 수 없습니다</Empty>;
  // Selects and dates save immediately, without the autosave buffer.
  const set = (k: string, v: unknown) => db.upsert("goals", { id: gid, [k]: v });
  for (const n of notes.rows) if (n.body) written.current.add(`${gid}|${n.period_type}|${n.period_key}`);
  const inType = notes.rows.filter((n) => n.period_type === ptype);
  const old = inType.map((n) => String(n.period_key)).filter((k) => written.current.has(`${gid}|${ptype}|${k}`));
  // Keys of one type sort by time as text. Newest first.
  const keys = [...new Set([...periodKeys(ptype, goal.start_date, goal.end_date), ...old])].sort().reverse();
  const cur = currentKey(ptype);
  const past = keys.filter((k) => k <= cur);
  const coming = keys.filter((k) => k > cur).reverse();
  const period = (k: string) => (
    <PeriodNote key={`${ptype}-${k}`} goalId={gid} type={ptype} pkey={k} label={periodName(ptype, k)} note={inType.find((n) => n.period_key === k)} isCurrent={k === cur} />
  );
  // Without a start date the section is only a hint, unless something was written before.
  const periods = !!goal.start_date || notes.rows.some((n) => written.current.has(`${gid}|${n.period_type}|${n.period_key}`));

  return (
    <div>
      {/* A fixed header title: the goal's name is the editable input below, and
          repeating it in the header showed the same name twice. */}
      <PageHeader
        title="목표"
        icon={<Icon svg={flagIcon} />}
        actions={
          <>
            <button className="btn ghost" aria-label="목표 목록" title="목표 목록" onClick={() => nav("/goals")}><Icon svg={backIcon} /> <span className="btn-label">목표 목록</span></button>
            <button className="btn danger" aria-label="목표 삭제" title="목표 삭제" onClick={async () => { if (await confirmDialog("이 목표와 기간별 기록을 모두 삭제할까요?", true)) { await db.remove("goals", gid); nav("/goals"); } }}><Icon svg={deleteIcon} /> <span className="btn-label">삭제</span></button>
          </>
        }
      />
      <input className="title-input" placeholder="목표 이름" aria-label="목표 이름" value={d.title} onChange={(e) => setD((x) => ({ ...x, title: e.target.value }))} autoFocus={!goal.title} />
      <div className="grid3" style={{ marginTop: 14 }}>
        <Field label="상태"><OptionSelect options={status} value={goal.status_id} onChange={(v) => set("status_id", v)} setKey="goal.status" /></Field>
        <Field label="카테고리"><OptionSelect options={cat} value={goal.category_id} onChange={(v) => set("category_id", v)} setKey="goal.category" /></Field>
        <Field label="시작 날짜"><DayBox value={goal.start_date ?? ""} onChange={(v) => set("start_date", v || null)} /></Field>
        <Field label="종료 날짜"><DayBox value={goal.end_date ?? ""} onChange={(v) => set("end_date", v || null)} /></Field>
      </div>
      <Field label="한 줄 요약 (카드에 표시)">
        <input value={d.summary} onChange={(e) => setD((x) => ({ ...x, summary: e.target.value }))} placeholder="왜 이 목표를 세웠는지, 완료 기준은 무엇인지" />
      </Field>
      <div className="section">
        <div className="section-title">상세 내용</div>
        <RichText value={d.body} onChange={(v) => setD((x) => ({ ...x, body: v }))} placeholder="목표의 배경, 성공 기준, 참고 자료, 포트폴리오로 남길 결과물 등" owner={{ table: "goals", id: gid }} />
      </div>
      <div className="section">
        <div className="section-title">기간별 기록</div>
        {!goal.start_date && <div className="section-hint">{periods ? "시작 날짜가 없어 새 기간은 만들지 않고, 전에 쓴 기록만 보여 줍니다." : "시작 날짜를 정하면 분기별·월별·주간별로 기록할 칸이 생깁니다."}</div>}
        {periods && <Tabs<PT> value={ptype} onChange={setPtype} items={[["quarter", "분기별"], ["month", "월별"], ["week", "주간별"]]} />}
        {periods && keys.length === 0 && !notes.loading && <Empty>이 단위로 쓴 기록이 없습니다</Empty>}
        {/* Current and past periods first (newest on top); future periods folded away.
            Drawn once the notes are read: a card decides by its note whether it starts open. */}
        {!notes.loading && past.map(period)}
        {!notes.loading && coming.length > 0 && (
          <div style={{ marginTop: 8 }}>
            <Fold head={<span className="muted">앞으로의 기간 {coming.length}개</span>}>{coming.map(period)}</Fold>
          </div>
        )}
      </div>
      <LooseFiles ownerTable="goals" ownerId={gid} texts={[d.body]} />
    </div>
  );
}
