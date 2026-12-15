import { richPlain } from "../../lib/rich";
import { useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { db, Row } from "../../lib/api";
import { useAutosave, useLoad, useOptions, useRows } from "../../lib/hooks";
import { usePref } from "../../lib/uiPrefs";
import { addDays, isoWeek, mmdd, parseYmd, quarterKey, today, weekRange, ym, ymd } from "../../lib/date";
import { LooseFiles } from "../../components/Attachments";
import { confirmDialog, Empty, Field, Fold, OptionSelect, PageHeader, Tabs } from "../../components/ui";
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
 * Top: title, status, category, dates, one-line summary, rich body and files.
 * Text fields autosave; the selects and dates are written at once.
 * Bottom "기간별 기록": a note per quarter, month or ISO week inside the goal's
 * date range (the `goal_notes` table, one row per goal + period type + period
 * key). Past and current periods are listed newest first; future ones are
 * folded under a <details>. A period's note row is created on first typing.
 */

/** Period type of a note; the chosen tab is the synced pref "goal-ptype". */
type PT = "quarter" | "month" | "week";

/** Starter text the "템플릿 넣기" button puts into an empty period note. */
const TEMPLATES: Record<PT, string> = {
  quarter: "### 이번 분기 목표\n- \n\n### 핵심 결과\n- \n\n### 회고\n- 잘한 점: \n- 아쉬운 점: \n",
  month: "### 이번 달 할 일\n- \n\n### 진행 상황\n- \n\n### 다음 달로 넘길 것\n- \n",
  week: "### 이번 주 할 일\n- \n\n### 한 일\n- \n\n### 메모\n- \n",
};

/**
 * Every period key between start and end (default: current year), newest first.
 * Keys: "YYYY-Www" (isoWeek), "YYYY-MM" or quarterKey's "YYYY-Qn"; labels are
 * for display. Capped at 260 weeks / 120 months so a far-off end date cannot
 * build an endless list.
 */
function periodKeys(type: PT, start?: string | null, end?: string | null): { key: string; label: string }[] {
  const a = start || `${today().slice(0, 4)}-01-01`;
  const b = end && end > a ? end : `${(start ?? today()).slice(0, 4)}-12-31`;
  const out: { key: string; label: string }[] = [];
  const seen = new Set<string>();
  if (type === "week") {
    // Monday-start weeks (the `1`) to match ISO week keys, whatever the user's week start.
    let d = weekRange(a, 1)[0];
    while (d <= b && out.length < 260) {
      const k = isoWeek(d);
      if (!seen.has(k)) {
        seen.add(k);
        const [s, e] = weekRange(d, 1);
        out.push({ key: k, label: `${k.slice(5)} · ${mmdd(s)}~${mmdd(e)}` });
      }
      d = addDays(d, 7);
    }
  } else {
    // Step month by month; for quarters three months share a key and `seen` keeps one.
    const d = parseYmd(a);
    d.setDate(1);
    while (ymd(d) <= b && out.length < 120) {
      const s = ymd(d);
      const k = type === "month" ? ym(d) : quarterKey(s);
      if (!seen.has(k)) {
        seen.add(k);
        out.push({ key: k, label: type === "month" ? `${d.getFullYear()}년 ${d.getMonth() + 1}월` : `${k.slice(0, 4)}년 ${k.slice(6)}분기` });
      }
      d.setMonth(d.getMonth() + 1);
    }
  }
  return out.reverse();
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
 */
function PeriodNote({ goalId, type, pkey, label, note, isCurrent }: { goalId: number; type: PT; pkey: string; label: string; note?: Row; isCurrent: boolean }) {
  const [open, setOpen] = useState(isCurrent || !!note?.body);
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
    <div className="card" style={{ marginBottom: 8, borderColor: isCurrent ? "var(--accent)" : undefined }}>
      {/* The fold head is a real button (keyboard, aria-expanded); "템플릿 넣기" sits beside it, since a button cannot hold a button. */}
      <div className="row nowrap">
        <button type="button" className="row-btn grow" aria-expanded={open} onClick={() => setOpen(!open)} style={{ display: "flex", alignItems: "center", gap: 8, minHeight: 30 }}>
          <Icon svg={open ? openIcon : foldedIcon} size={20} />
          <b style={{ flexShrink: 0 }}>{label}</b>
          {isCurrent && <span className="badge ok">현재</span>}
          {/* Folded: a one-line plain-text preview (markdown marks and line breaks flattened). */}
          {!open && body && <span className="faint small ellipsis grow">{richPlain(body).replace(/[#\-\n]+/g, " ").trim()}</span>}
        </button>
        {open && !body && <button className="btn sm" onClick={() => setBody(TEMPLATES[type])}>템플릿 넣기</button>}
      </div>
      {open && <RichText value={body} onChange={setBody} placeholder="이 기간의 계획, 진행, 회고를 적어 보세요" owner={note?.id ? { table: "goal_notes", id: note.id } : undefined} ensureOwner={ensureNote} />}
    </div>
  );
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
  const notes = useRows("goal_notes", { filters: [{ col: "goal_id", op: "=", value: gid }, { col: "period_type", op: "=", value: ptype }] });
  // Title, summary and body autosave as one set; the buffer picks up the loaded
  // goal once it arrives (useAutosave follows its outside value).
  const [d, setD] = useAutosave({ title: goal?.title ?? "", summary: goal?.summary ?? "", body: goal?.body ?? "" }, (v) => db.upsert("goals", { id: gid, ...v }));

  // (These returns come after every hook call, as React requires.)
  if (data === null) return <Empty>불러오는 중…</Empty>;
  if (!goal) return <Empty>목표를 찾을 수 없습니다</Empty>;
  // Selects and dates save immediately, without the autosave buffer.
  const set = (k: string, v: unknown) => db.upsert("goals", { id: gid, [k]: v });
  const keys = periodKeys(ptype, goal.start_date, goal.end_date);
  const cur = currentKey(ptype);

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
        <Field label="시작 날짜"><input type="date" value={goal.start_date ?? ""} onChange={(e) => set("start_date", e.target.value || null)} /></Field>
        <Field label="종료 날짜"><input type="date" value={goal.end_date ?? ""} onChange={(e) => set("end_date", e.target.value || null)} /></Field>
      </div>
      <Field label="한 줄 요약 (카드에 표시)">
        <input value={d.summary} onChange={(e) => setD((x) => ({ ...x, summary: e.target.value }))} placeholder="왜 이 목표를 세웠는지, 완료 기준은 무엇인지" />
      </Field>
      <div className="section">
        <div className="section-title">상세 내용</div>
        <RichText value={d.body} onChange={(v) => setD((x) => ({ ...x, body: v }))} placeholder="목표의 배경, 성공 기준, 참고 자료, 포트폴리오로 남길 결과물 등" owner={{ table: "goals", id: gid }} />
      </div>
      <LooseFiles ownerTable="goals" ownerId={gid} texts={[d.body]} />
      <div className="section">
        <div className="section-title">기간별 기록</div>
        <Tabs<PT> value={ptype} onChange={setPtype} items={[["quarter", "분기별"], ["month", "월별"], ["week", "주간별"]]} />
        {/* Current and past periods first (newest on top); future periods folded away. */}
        {keys.filter((k) => k.key <= cur).map((k) => (
          <PeriodNote key={`${ptype}-${k.key}`} goalId={gid} type={ptype} pkey={k.key} label={k.label} note={notes.rows.find((n) => n.period_key === k.key)} isCurrent={k.key === cur} />
        ))}
        {keys.some((k) => k.key > cur) && (
          <div style={{ marginTop: 8 }}>
            <Fold head={<span className="muted">앞으로의 기간 {keys.filter((k) => k.key > cur).length}개</span>}>
              {keys.filter((k) => k.key > cur).reverse().map((k) => (
                <PeriodNote key={`${ptype}-${k.key}`} goalId={gid} type={ptype} pkey={k.key} label={k.label} note={notes.rows.find((n) => n.period_key === k.key)} isCurrent={false} />
              ))}
            </Fold>
          </div>
        )}
      </div>
    </div>
  );
}
