import { useEffect, useRef, useState } from "react";
import { db, Row } from "../../lib/api";
import { useRows, useSettingRow } from "../../lib/hooks";
import { addUnsaved, useUnsaved } from "../../lib/unsaved";
import { userWrite } from "../../lib/failedWrites";
import { askNotifyPermission, parseTimes, remindKey } from "../daily/reminders";
import { isAndroid } from "../../lib/platform";
import { WEEKDAYS } from "../../lib/date";
import { confirmDialog, Empty, Fold, HeaderActions, Modal, MoveButtons, SteadyText, toast } from "../../components/ui";
import { Icon } from "../../components/Icon";
import closeIcon from "@material-symbols/svg-400/rounded/close.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import { EmojiPicker, PresetIcon } from "../../components/EmojiPicker";
import { DayBox } from "../../components/DayBox";
import { ColorField } from "../../components/ColorField";
import { archivedFields, isArchived, templateFields, templateText } from "../diary/template";
import { retrying, useTemplateRepair } from "../diary/repair";

type BulkOps = Parameters<typeof db.bulk>[0];

/**
 * Changes the diary templates (`plan` gives the writes, worked out from the
 * templates as read). Only templates are written, never a diary entry: a
 * template only fills a new day, and a written day never changes with one
 * (see deleteTemplate). Every row written must still be as read (`expect`);
 * if one changed meanwhile (a sync), it all starts again from a fresh read
 * (see retrying). `action` names what the user did (see userWrite).
 */
function changeTemplates(action: string, plan: (before: Row[]) => { ops: BulkOps }) {
  // A card's text needs no note when its read fails: the card keeps it as unsaved.
  return userWrite("template:" + action, () => retrying(async () => {
    const before = await db.list("diary_templates");
    const { ops } = plan(before);
    const asRead = new Map(before.map((t) => [t.id, { name: t.name, fields_json: t.fields_json, is_default: t.is_default, sort: t.sort }]));
    const checked = ops.map((o) => {
      const id = o.delete ?? (o.row?.id as number | undefined);
      const was = id === undefined ? undefined : asRead.get(id);
      return was ? { ...o, expect: was } : o;
    });
    await db.bulk(checked);
  }), action.startsWith("save"));
}

/**
 * "Deletes" template `t`: archives it (see template.ts isArchived) - no
 * longer listed or offered, but kept, so every day written with it shows as
 * it did: one here, and one another device wrote with it and syncs later
 * (which this device cannot know of now). No diary entry is written.
 */
function deleteTemplate(t: Row) {
  return changeTemplates("delete" + t.id, (before) => {
    const cur = before.find((x) => x.id === t.id);
    if (!cur) return { ops: [] };
    return { ops: [{ table: "diary_templates", row: { id: cur.id, fields_json: archivedFields(cur), is_default: 0 } }] };
  });
}
import { RichText } from "../../components/RichText";
import { nthColor, usePalette } from "../../lib/colors";
import { AddRow, DeleteButton, HideButton, LabelInput, BlurInput, moveRow } from "./listEdit";

// Two settings tabs that edit "templates" used by other pages:
//   - DiarySection (일기 템플릿): diary templates (`diary_templates`), each a
//     text a new diary day starts from (stored as in features/diary/template).
//   - DailySection (일일 관리 항목): the items of the daily tracker
//     (`daily_presets`) with an icon, color, kind (check / memo) and an
//     optional "must do on" rule (`daily_rules`).
// Shown by: Settings.

// Edits not saved yet, by template id: leaving the tab keeps them until the app
// closes (which asks first), so coming back shows them still waiting to be saved.
const unsaved = new Map<number, { name: string; body: string; base: { name: string; fields_json: string } }>();
// Templates being deleted here: their unsaved edits are neither announced nor
// keep the card listed, but stay in `unsaved` until the delete has worked.
const deleting = new Set<number>();
addUnsaved(() => [...unsaved.keys()].some((id) => !deleting.has(id)));

/**
 * One diary template as a foldable card: rename, make default, delete, and
 * write its text like a memo (headings, checkboxes, toggles, ...). Unlike
 * most of the app this does not autosave: edits stay local (`dirty`) until
 * 저장 is pressed, so its row stays in view while the text scrolls. An older template made of fields shows
 * as text here and is stored as text when saved.
 */
function TemplateEditor({ t }: { t: Row }) {
  const [kept] = useState(() => unsaved.get(t.id));
  const [name, setName] = useState(kept?.name ?? t.name);
  const [body, setBody] = useState(() => kept?.body ?? templateText(t));
  const [dirty, setDirty] = useState(!!kept);
  const [saving, setSaving] = useState(false);
  // Counts edits: one made while a save runs keeps the card unsaved.
  const rev = useRef(0);
  // The name and text as shown now: a save (or the save again after the
  // conflict question) writes what is there then, not what was there when
  // 저장 was pressed.
  const latest = useRef({ name, body, t });
  latest.current = { name, body, t };
  const edited = () => {
    rev.current++;
    setDirty(true);
  };
  // The stored name and text the edits here started from: a save finding
  // something else stored (changed on another device meanwhile) asks first.
  const base = useRef(kept?.base ?? { name: t.name, fields_json: t.fields_json });
  const setBase = (b: { name: string; fields_json: string }) => {
    base.current = b;
    const k = unsaved.get(t.id);
    if (k) k.base = b;
  };
  useEffect(() => {
    if (dirty) unsaved.set(t.id, { name, body, base: base.current });
    else unsaved.delete(t.id);
  }, [t.id, name, body, dirty]);
  useEffect(() => () => {
    if (unsaved.has(t.id) && !deleting.has(t.id)) toast("저장하지 않은 템플릿 수정이 있습니다. 일기 템플릿으로 돌아가면 이어서 저장할 수 있습니다.");
  }, [t.id]);
  // A change saved elsewhere (another device, 기본으로) is shown unless there are unsaved edits here.
  useEffect(() => {
    if (dirty) return;
    setName(t.name);
    setBody(templateText(t));
    base.current = { name: t.name, fields_json: t.fields_json };
  }, [t.name, t.fields_json]); // eslint-disable-line react-hooks/exhaustive-deps
  const save = async (): Promise<void> => {
    const at = rev.current;
    const now = latest.current;
    let row = { id: t.id, name: now.name, fields_json: templateFields(now.body, now.t) };
    const found: { row: Row | null } = { row: null };
    setSaving(true);
    try {
      await changeTemplates("save" + t.id, (before) => {
        const cur = before.find((x) => x.id === t.id);
        // Deleted (archived) meanwhile, in another window or on another
        // device: a save here must not bring it back.
        if (!cur || isArchived(cur)) throw new Error("이 템플릿은 다른 곳에서 삭제되었습니다.");
        // From the template as stored now (an older field kept by it, see
        // templateFields), not as this card last showed it.
        row = { id: t.id, name: now.name, fields_json: templateFields(now.body, cur) };
        const same = (x: Record<string, unknown>, y: Record<string, unknown>) => x.name === y.name && x.fields_json === y.fields_json;
        if (!same(cur, base.current) && !same(cur, row)) {
          found.row = cur;
          throw new Error("changed elsewhere");
        }
        return { ops: [{ table: "diary_templates", row }] };
      });
      setBase({ name: row.name, fields_json: row.fields_json });
      if (rev.current === at) {
        // Here too, not only in the effect above: the card may be closed by now.
        const k = unsaved.get(t.id);
        if (k && k.name === now.name && k.body === now.body) unsaved.delete(t.id);
        setDirty(false);
      }
    } catch (e) {
      if (!found.row) toast(String(e), "error");
    } finally {
      setSaving(false);
    }
    const theirs = found.row;
    if (!theirs) return;
    // Saved on another device since the edits here began: never overwritten unasked.
    setBase({ name: theirs.name, fields_json: theirs.fields_json });
    if (await confirmDialog("다른 기기에서 이 템플릿이 먼저 바뀌었습니다. 지금 적은 내용으로 덮어쓸까요? 취소하면 다른 기기에서 바꾼 내용을 불러오고 여기서 고친 내용은 버립니다.", true)) return save();
    setName(theirs.name);
    setBody(templateText(theirs));
    unsaved.delete(t.id);
    setDirty(false);
  };
  const del = async () => {
    if (!(await confirmDialog(`'${t.name}' 템플릿을 삭제할까요? 이미 쓴 일기 내용은 남습니다.`, true))) return;
    deleting.add(t.id);
    try {
      await deleteTemplate(t);
      unsaved.delete(t.id);
    } catch (e) {
      toast(String(e), "error");
    } finally {
      deleting.delete(t.id);
    }
  };
  return (
    // One line, and "저장 안 됨" keeps its place at the end while it is not shown:
    // the head must not grow over the box being typed in.
    <Fold head={
      <span className="row nowrap grow">
        <b className="ellipsis">{t.name || "이름 없는 템플릿"}</b>
        {t.is_default ? <span className="badge ok nowrap" style={{ flexShrink: 0 }}>기본</span> : null}
        <span className="badge warn nowrap" style={{ flexShrink: 0, marginLeft: "auto", visibility: dirty ? undefined : "hidden" }}>저장 안 됨</span>
      </span>
    }>
      <div className="edit-row one-line" style={{ marginBottom: 8 }}>
        <input className="grow" style={{ fontWeight: 650 }} value={name} aria-label="템플릿 이름" onChange={(e) => { setName(e.target.value); latest.current = { ...latest.current, name: e.target.value }; edited(); }} />
        <div className="edit-tools">
        {/* "기본으로" (make default) rewrites is_default, in one write, on the templates where it changes, so exactly one is default.
            The default's own button stays, disabled and as wide, so the name box beside it keeps its width. */}
        <button className="btn sm" disabled={!!t.is_default} onClick={() => changeTemplates("default", (before) => {
          // Deleted (archived) meanwhile: never made default again.
          if (!before.some((x) => x.id === t.id && !isArchived(x))) throw new Error("이 템플릿은 다른 곳에서 삭제되었습니다.");
          return { ops: before.filter((x) => !!x.is_default !== (x.id === t.id)).map((x) => ({ table: "diary_templates" as const, row: { id: x.id, is_default: x.id === t.id ? 1 : 0 } })) };
        }).catch((e) => toast(String(e), "error"))}><SteadyText sizes={["기본으로"]}>{t.is_default ? "기본" : "기본으로"}</SteadyText></button>
        <DeleteButton label={`${t.name || "이름 없는"} 템플릿`} onDelete={del} />
        </div>
      </div>
      {/* No owner: a template holds text only (a file would belong to no diary day). */}
      <RichText value={body} onChange={(v) => { setBody(v); latest.current = { ...latest.current, body: v }; edited(); }} placeholder="새 일기에 미리 채워 둘 내용을 적으세요" toolbar />
      <div className="row nowrap save-bar">
        <span className="small muted grow" style={{ textAlign: "right", visibility: dirty ? undefined : "hidden" }}>저장하지 않은 변경이 있습니다</span>
        <button className="btn primary" onClick={save} disabled={!dirty || saving}><SteadyText sizes={["저장 중…"]}>{saving ? "저장 중…" : dirty ? "저장" : "저장됨"}</SteadyText></button>
      </div>
    </Fold>
  );
}

/** The text a new template starts with: headings to write under and a checkbox (editor blocks, see lib/rich). */
const NEW_TEMPLATE = (() => {
  const text = (s: string) => [{ type: "text", text: s, styles: {} }];
  const h = (s: string) => ({ type: "heading", props: { level: 3 }, content: text(s) });
  const p = { type: "paragraph", content: [] };
  return JSON.stringify([h("오늘 있었던 일"), p, h("감사한 일"), p, h("내일 할 일"), { type: "checkListItem", props: { checked: false }, content: [] }]);
})();

/**
 * The 일기 템플릿 tab: every diary template, and "템플릿 추가" in the app
 * header (HeaderActions, shown only while this tab is open; the first
 * template made becomes the default).
 */
export function DiarySection() {
  const { rows: all, loading } = useRows("diary_templates", { order: [["sort", "asc"], ["id", "asc"]] });
  useTemplateRepair(all);
  // Archived ones (deleted, kept for the days written with them) are not listed,
  // but one deleted on another device stays while it has unsaved edits here, to copy them out.
  const rows = all.filter((t) => !isArchived(t) || (unsaved.has(t.id) && !deleting.has(t.id)));
  // Keyed by id only: a save elsewhere updates the open card in place (see
  // TemplateEditor), so unsaved edits in the other cards survive it.
  return (
    <div>
      <HeaderActions>
        <button className="btn primary" onClick={() =>
            changeTemplates("add", (before) => {
              // Last in the list order (sort), so it never becomes the one an older app falls back to.
              const row = { name: "새 템플릿", fields_json: templateFields(NEW_TEMPLATE), is_default: before.some((t) => !isArchived(t)) ? 0 : 1, sort: before.reduce((m, r) => Math.max(m, Number(r.sort) || 0), -1) + 1 };              return { ops: [{ table: "diary_templates", row }] };
            }).catch((e) => toast(String(e), "error"))
          } aria-label="템플릿 추가" title="템플릿 추가"><Icon svg={addIcon} /> <span className="btn-label">템플릿 추가</span></button>
      </HeaderActions>
      <p className="tab-intro">새 일기를 쓸 때 미리 채워 둘 글 양식입니다. 메모처럼 제목, 체크박스, 토글 등을 넣어 자유롭게 꾸미세요. 기본 템플릿이 새 날짜에 채워지고, 일기 화면에서 다른 템플릿을 고를 수도 있습니다.</p>
      {!loading && rows.length === 0 && <Empty>템플릿이 없습니다. 일기는 빈 페이지로 시작합니다</Empty>}
      {rows.map((t) => <TemplateEditor key={t.id} t={t} />)}
    </div>
  );
}

// ---------------- Daily presets & recurrence ----------------

/**
 * A daily item's "must do on" rule (a `daily_rules` row; "" = none). Its
 * `value`: weekday = "0,1,..." (indexes into WEEKDAYS), monthday = "1,15",
 * date = "YYYY-MM-DD,..."; daily has none.
 */
type RuleType = "" | "daily" | "weekday" | "monthday" | "date";
/** The value a rule starts with when its type is chosen. */
const RULE_START: Record<RuleType, string> = { "": "", daily: "", weekday: "1,2,3,4,5", monthday: "1", date: "" };
/** The parts of a rule's value. */
const parts = (v: string) => v.split(",").filter(Boolean);

/**
 * The reminder times of a daily item with a "must do on" rule (none by
 * default): a time box adds one, and each time is a chip after it that removes
 * itself when pressed (before it, every added time would push the button just
 * pressed along). Stored and fired as described in features/daily/reminders.
 */
function RemindRow({ presetId }: { presetId: number }) {
  const { value, loading, save } = useSettingRow(remindKey(presetId));
  const times = parseTimes(value);
  const [time, setTime] = useState("09:00");
  // Changed since the last 알림 추가 (the box keeps its time after one).
  const [typed, setTyped] = useState(false);
  useUnsaved(typed && parseTimes(time).some((x) => !times.includes(x)));
  const add = async () => {
    if (!parseTimes(time).length) return;
    if (!(await askNotifyPermission())) toast("알림 권한이 꺼져 있어 이 폰에서는 울리지 않습니다. 휴대폰 설정에서 Self Manager 알림을 허용해 주세요.", "error");
    setTyped(false); // from here the save itself is waited for, or noted if it fails
    await save((stored) => parseTimes([...parseTimes(stored), time].join(",")).join(","));
  };
  return (
    <div className="row" style={{ marginTop: 8 }}>
      <span className="muted small">알림</span>
      {/* Its own width (no fixed one): Android shows "오전 09:00" plus a clock icon, wider than on a PC. */}
      <span className="row nowrap" style={{ gap: 6 }}>
        <input type="time" value={time} onChange={(e) => { setTime(e.target.value); setTyped(true); }} aria-label="알림 시각" style={{ flex: "none", minWidth: 130 }} />
        <button type="button" className="btn sm" onClick={add}><Icon svg={addIcon} /> 알림 추가</button>
      </span>
      {!loading && times.length === 0 && <span className="faint small">알림 없음</span>}
      {times.map((x) => (
        <button key={x} className="btn sm" onClick={() => save((stored) => parseTimes(stored).filter((y) => y !== x).join(","))} aria-label={`${x} 알림 빼기`} title="빼기">
          {x} <Icon svg={closeIcon} />
        </button>
      ))}
    </div>
  );
}

/** Emoji + background colour of a daily item. Without an emoji the colour is a dot, as before. */
function IconModal({ p, onClose }: { p: Row; onClose: () => void }) {
  const set = (row: Record<string, unknown>) => db.upsert("daily_presets", { id: p.id, ...row });
  return (
    <Modal open wide steady onClose={onClose} title={`${p.label} 아이콘과 색`} footer={<button className="btn primary" onClick={onClose}>완료</button>}>
      <div className="row" style={{ marginBottom: 12 }}>
        <span className="muted small">미리 보기</span>
        <span className="preset-btn done" style={{ ["--c" as any]: p.color || "var(--accent)" }}><PresetIcon emoji={p.emoji} color={p.color} />{p.label}</span>
      </div>
      <div className="icon-edit">
        <div>
          <div className="field-label" style={{ marginBottom: 6 }}>이모지</div>
          <EmojiPicker value={p.emoji ?? null} onChange={(e) => set({ emoji: e })} />
        </div>
        <div>
          <div className="field-label" style={{ marginBottom: 6 }}>배경색 {p.emoji ? "(이모지 뒤 원 색)" : "(이모지가 없으면 점 색)"}</div>
          <ColorField value={p.color} onChange={(c) => set({ color: c })} none="var(--accent)" />
        </div>
      </div>
    </Modal>
  );
}

/**
 * One daily item as a foldable card: icon and color, label (saved on leaving
 * the box), kind, order, hide/show, delete, and its "must do on" rule.
 * `rules` = this item's daily_rules rows; `list`/`i` = all items and its place.
 * Changes are written straight to the database.
 */
function PresetRow({ p, rules, i, list }: { p: Row; rules: Row[]; i: number; list: Row[] }) {
  const [iconOpen, setIconOpen] = useState(false);
  const rule = rules[0];
  const type = (rule?.rule_type ?? "") as RuleType;
  const value: string = rule?.value ?? "";
  // Changes run one after another, each worked out from the rule as stored then:
  // two quick presses must not both start from the one on screen.
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const setRule = (change: (type: RuleType, value: string) => [RuleType, string]) => {
    const write = () => userWrite("rule" + p.id, async () => {
      const [first, ...extra] = await db.list("daily_rules", { filters: [{ col: "preset_id", op: "=", value: p.id }], order: [["id", "asc"]] });
      const [t, v] = change((first?.rule_type ?? "") as RuleType, first?.value ?? "");
      // One rule per preset in this UI: the first row is changed in place, any other one goes.
      const ops: BulkOps = extra.map((r) => ({ table: "daily_rules" as const, delete: r.id }));
      if (first && t === first.rule_type) {
        if (v !== (first.value ?? "")) ops.push({ table: "daily_rules", row: { id: first.id, value: v } });
      } else {
        if (first) ops.push({ table: "daily_rules", delete: first.id });
        if (t) ops.push({ table: "daily_rules", row: { preset_id: p.id, rule_type: t, value: v } });
      }
      if (ops.length) await db.bulk(ops);
    });
    const next = queue.current.catch(() => undefined).then(write);
    queue.current = next;
    return next;
  };
  /** Adds `x` to the rule's list or takes it out (`on` left out: the other way round). */
  const setPart = (t: RuleType, x: string, on?: boolean) =>
    setRule((stored, v) => {
      if (on === false && stored !== t) return [stored, v]; // another type by now: nothing to take out
      const s = new Set(stored === t ? parts(v) : []);
      if (on ?? !s.has(x)) s.add(x);
      else s.delete(x);
      return [t, [...s].sort().join(",")];
    });
  const days = new Set(type === "weekday" ? parts(value) : []);
  // Swap with the neighbour and save the whole order (see listEdit).
  const move = (d: number) => moveRow("daily_presets", list, i, d);
  return (
    // One line (a long name is cut): the head must not wrap when " · 숨김" is added, over the button just pressed.
    <Fold faded={!!p.archived} head={<span className="row nowrap grow"><PresetIcon emoji={p.emoji} color={p.color} /> <b className="ellipsis">{p.label}</b> <span className="faint small nowrap" style={{ flexShrink: 0 }}>{p.kind === "memo" ? "메모형" : "체크형"}{p.archived ? " · 숨김" : ""}</span></span>}>
      {/* .edit-row: on a phone the icon + name take the first line and the controls wrap below (see styles.css). */}
      <div className="edit-row">
        <button type="button" className="btn icon-pick" onClick={() => setIconOpen(true)} aria-label={`${p.label} 이모지·배경색`} title="이모지·배경색"><PresetIcon emoji={p.emoji} color={p.color} /></button>
        {iconOpen && <IconModal p={p} onClose={() => setIconOpen(false)} />}
        <LabelInput table="daily_presets" row={p} label="항목 이름" />
        <div className="edit-tools">
          <select value={p.kind} aria-label="종류" onChange={(e) => db.upsert("daily_presets", { id: p.id, kind: e.target.value })} style={{ width: 110 }}>
            <option value="check">체크형</option>
            <option value="memo">메모형</option>
          </select>
          <MoveButtons index={i} count={list.length} label={p.label} onMove={move} />
          <HideButton table="daily_presets" row={p} />
          <DeleteButton label={p.label} onDelete={async () => (await confirmDialog(`'${p.label}' 항목을 삭제할까요? 이미 남긴 기록은 '메모'로 표시됩니다.`, true)) && db.remove("daily_presets", p.id)} />
        </div>
      </div>
      <div className="row" style={{ marginTop: 10 }}>
        <label className="label-pair">
          <span className="muted small">꼭 해야 하는 날</span>
          <select value={type} onChange={(e) => { const t = e.target.value as RuleType; void setRule((stored, v) => [t, stored === t ? v : RULE_START[t]]); }} style={{ width: 130 }}>
            <option value="">지정 안 함</option>
            <option value="daily">매일</option>
            <option value="weekday">요일마다</option>
            <option value="monthday">매월 며칠</option>
            <option value="date">특정 날짜</option>
          </select>
        </label>
        {type === "weekday" && (
          <div className="row" role="group" aria-label="요일" style={{ gap: 4 }}>
            {WEEKDAYS.map((w, k) => (
              <button key={k} type="button" aria-pressed={days.has(String(k))} className={`btn sm ${days.has(String(k)) ? "primary" : ""}`} onClick={() => void setPart("weekday", String(k))}>{w}</button>
            ))}
          </div>
        )}
        {type === "monthday" && <BlurInput value={value} aria-label="매월 며칠 (쉼표로 구분)" placeholder="예: 1,15" clean={(s) => s.replace(/\s/g, "")} onSave={(v) => setRule(() => ["monthday", v])} style={{ width: 120 }} />}
        {type === "date" && (
          <>
            <DayBox value="" aria-label="날짜 추가" onChange={(v) => v && setPart("date", v, true)} />
            {parts(value).map((d) => <button key={d} type="button" className="btn sm" onClick={() => void setPart("date", d, false)} aria-label={`${d} 빼기`} title="빼기">{d} <Icon svg={closeIcon} /></button>)}
          </>
        )}
      </div>
      {type && <RemindRow presetId={p.id} />}
    </Fold>
  );
}

/**
 * The 일일 관리 항목 tab: add an item (Enter adds, except mid-IME) and edit the
 * existing ones. New items are check-type and take the next color in turn.
 */
export function DailySection() {
  const presets = useRows("daily_presets", { order: [["sort", "asc"], ["id", "asc"]] });
  const rules = useRows("daily_rules", { order: [["id", "asc"]] });
  const [palette] = usePalette();
  const add = (label: string) => db.upsert("daily_presets", { label, kind: "check", sort: presets.rows.length, color: nthColor(palette, presets.rows.length) });
  return (
    <div>
      <p className="tab-intro">
        일일 관리에서 날짜를 눌러 추가할 항목입니다. <b>꼭 해야 하는 날</b>을 정해 두면 그날 칸에 흐리게 미리 나타나고, 실제로 하면 진하게 바뀝니다.
        {" "}꼭 해야 하는 날에는 <b>알림</b>을 받을 수도 있습니다(기본은 알림 없음, 그날 이미 기록했으면 울리지 않음).
        {isAndroid ? " 앱을 닫아 두어도 진동과 함께 울립니다." : " PC에서는 앱이 켜져 있는 동안 울립니다."}
      </p>
      <div style={{ marginBottom: 12 }}>
        <AddRow label="새 항목" placeholder="새 항목 (예: 영양제, 스트레칭)" onAdd={add} />
      </div>
      {!presets.loading && presets.rows.length === 0 && <Empty>아직 항목이 없습니다. 위에서 추가하세요</Empty>}
      {presets.rows.map((p, i) => <PresetRow key={p.id} p={p} i={i} list={presets.rows} rules={rules.rows.filter((r) => r.preset_id === p.id)} />)}
    </div>
  );
}
