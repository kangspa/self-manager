import type { Row } from "../../lib/api";
import { parseJson } from "../../lib/json";
import { appendRich, parseBlocks, richPlain, type RichBlock } from "../../lib/rich";

// How the diary stores its text, without changing the database layout (so a
// phone or PC that is not updated yet keeps working on the same synced file):
//
// - A template (`diary_templates.fields_json`) is a star field and a text field
//   whose `text` is the template (editor blocks as JSON, like a memo):
//     [{ "key": "mood", "label": "별점", "type": "rating" },
//      { "key": "body", "label": "내용", "type": "longtext", "text": "<text>", "legacy": [...] }]
//   An older app reads that as a template with stars and one long text, so
//   it shows and keeps both. `legacy` = the fields the template had before it
//   became text, so older entries written with it keep their labels. One made
//   from an older template keeps that one's star field key (not "mood"), as
//   the days written with it hold their stars there.
//   A template only fills a new day: no template change ever writes a diary
//   entry. One deleted while a written day still needs it is archived
//   instead (`"archived": true` on its first field; see isArchived).
// - An entry (`diary_entries.values_json`) is { "body": "<text>", "mood": n };
//   the stars are also in the `mood` column (lists and widgets read that).
//   The copy in values is for an older app, which takes the column from it on
//   every save (without it, any edit there cleared the stars).
//
// Older templates were lists of typed fields (text, rating, checkbox, ...) and
// their entries held one value per field. Those are converted to text when
// shown (templateText / entryBody) and stored in the new form on the next
// save. A value's own type decides how it is shown, never the field's: a
// field's type could be changed after values were written (a checkbox turned
// into long text left `false` where text was expected, and the page crashed).
// Values an older app adds next to "body" are shown under the text the same
// way when the day is opened, and apart while it is open (see splitEntry), so
// nothing written on a device not updated yet is lost.
//
// Used by: features/diary/Diary, features/diary/preview,
// features/settings/TemplateSections.

export const BODY = "body";
/** The key of the stars, in values and in a template's star field. */
const MOOD = "mood";

/** A field of a template, as stored (any shape may come from another version). */
type StoredField = { key?: unknown; label?: unknown; type?: unknown; text?: unknown; legacy?: unknown };

const isObj = (x: unknown): x is StoredField => !!x && typeof x === "object" && !Array.isArray(x);
const text = (s: string) => (s ? [{ type: "text", text: s, styles: {} }] : []);
const heading = (s: string): RichBlock => ({ type: "heading", props: { level: 3 }, content: text(s) });
const para = (s = ""): RichBlock => ({ type: "paragraph", content: text(s) });

/** The stored fields of a template, [] when missing or not a list. */
function storedFields(t?: Row | null): StoredField[] {
  const f = parseJson<unknown>(t?.fields_json, []);
  return Array.isArray(f) ? f.filter(isObj) : [];
}

/** The text field of a template in the new form, if it is one. */
const ownField = (fields: StoredField[]) => fields.find((f) => f.key === BODY && typeof f.text === "string");

/**
 * The fields a template was made of before it became text: its `legacy`
 * list, or all its fields while it is still in the older form.
 */
function legacyOf(fields: StoredField[]): StoredField[] {
  const own = ownField(fields);
  if (!own) return fields;
  return Array.isArray(own.legacy) ? own.legacy.filter(isObj) : [];
}

/** A label as text ("" for anything else). */
const str = (v: unknown) => (typeof v === "string" ? v : "");

/**
 * The template's text ("" = blank page). An older field list becomes one
 * heading per field with an empty line under it (a checkbox field becomes a
 * check item); its star fields are dropped, as every entry has stars now.
 */
export function templateText(t?: Row | null): string {
  const fields = storedFields(t);
  const own = ownField(fields);
  if (own) return own.text as string;
  const blocks: RichBlock[] = [];
  for (const f of fields) {
    const label = str(f.label).trim();
    if (f.type === "rating" || !label) continue;
    if (f.type === "checkbox") blocks.push({ type: "checkListItem", props: { checked: false }, content: text(label) });
    else blocks.push(heading(label), para());
  }
  return blocks.length ? JSON.stringify(blocks) : "";
}

/**
 * `fields_json` for a template with this text. `t` = the template being
 * saved (none for a new one): the fields it was made of before (and any an
 * older app added to it) are carried over as `legacy`.
 */
export function templateFields(body: string, t?: Row | null): string {
  const fields = storedFields(t);
  // The star field keeps its key: an older app reads the stars of the days
  // written with this template from it, and a template change never rewrites
  // those days (their copies stay where they are).
  const stars = ratingKeyOf(fields) ?? MOOD;
  // Fields an older app added next to the text count as older fields too.
  const added = ownField(fields) ? fields.filter((f) => f.key !== BODY && f.key !== MOOD && f.key !== stars) : [];
  const legacy: StoredField[] = [];
  for (const f of [...legacyOf(fields), ...added]) if (f.key !== BODY && !legacy.some((x) => x.key === f.key)) legacy.push(f);
  return JSON.stringify([
    // A deleted (archived) one stays so (see isArchived).
    { key: stars, label: "별점", type: "rating", ...(isArchived(t) ? { archived: true } : {}) },
    { key: BODY, label: "내용", type: "longtext", text: body, ...(legacy.length ? { legacy } : {}) },
  ]);
}

/** The key of the first star field (the one an older app reads the stars from), when usable. */
function ratingKeyOf(fields: StoredField[]): string | null {
  const k = str(fields.find((f) => f.type === "rating")?.key);
  return k && k !== BODY ? k : null;
}

/**
 * Whether template `t` was deleted: kept (so every day written with it,
 * synced from any device at any time, shows as it did) but no longer offered
 * or listed. Marked on its first field (an older app ignores the mark).
 */
export const isArchived = (t?: Row | null) => storedFields(t).some((f) => (f as { archived?: unknown }).archived === true);

/** `fields_json` of template `t` marked as deleted (see isArchived). */
export function archivedFields(t: Row): string {
  const fields = storedFields(t);
  const marked = fields.length ? fields : (JSON.parse(templateFields("", t)) as StoredField[]);
  return JSON.stringify(marked.map((f, i) => (i === 0 ? { ...f, archived: true } : f)));
}

/** An entry's stored values as an object ({} when missing or broken). */
function storedValues(r?: Row | null): Record<string, unknown> {
  const v = parseJson<unknown>(r?.values_json, {});
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
}

/** Whole stars 1-5, or null. */
const asStars = (v: unknown) => (typeof v === "number" && Number.isInteger(v) && v >= 1 && v <= 5 ? v : null);
// What a stars copy can hold: 1-5, 0 (cleared by an older app) or nothing.
// Any other number (8000 steps) is a value of its own, never taken for one.
const starsLike = (v: unknown) => v == null || v === 0 || asStars(v) !== null;

/** An entry's stars (null = none): the `mood` column, else the copy in its values. */
export function entryStars(r: Row | null | undefined): number | null {
  // 0 in the column: an older app cleared the stars (this app writes null or
  // 1-5); the copy under "mood" it does not know about is stale.
  if (r?.mood === 0) return null;
  return asStars(r?.mood) ?? asStars(storedValues(r)[MOOD]);
}

/** One older value as blocks, under its label. Its type, not the field's, decides the form. */
function valueBlocks(label: string, v: unknown): RichBlock[] {
  if (v == null || v === "") return [];
  if (typeof v === "boolean") return [{ type: "checkListItem", props: { checked: v }, content: text(label) }];
  if (typeof v === "string") {
    const blocks = parseBlocks(v);
    if (blocks && !blocks.length) return [];
    return [heading(label), ...(blocks ?? v.split("\n").map((l) => para(l)))];
  }
  if (typeof v === "number" || typeof v === "object") return [heading(label), para(typeof v === "number" ? String(v) : JSON.stringify(v))];
  return [];
}

/**
 * An entry's text: its "body", followed by any other value (an older entry,
 * or values an older app added next to the body), each under its field's
 * label in the template's order, then values whose field is gone. The value
 * that is the entry's stars is left out (shown as stars); another star value
 * shows as "★★★". `templates` = all templates, to find the labels.
 */
export function entryBody(r: Row | null | undefined, templates: Row[]): string {
  const vals = storedValues(r);
  const fields = entryFields(r, templates);
  const stars = entryStars(r);
  // The one value that is the stars: the template's first star field when it
  // matches them (an older app saving through a field-list template sets the
  // column from it, leaving a stale "mood" copy), else "mood". "mood" itself
  // as a number is this app's copy of the stars and is never shown as text.
  const rk = str(fields.find((f) => f.type === "rating" && f.key !== MOOD && str(f.key) in vals)?.key);
  const starKey = rk && vals[rk] === stars ? rk : MOOD in vals ? MOOD : rk;
  const sk = starsKeyOf(r?.template_id, templates);
  const keys = new Set([...fields.map((f) => str(f.key)).filter((k) => k in vals), ...Object.keys(vals)]);
  keys.delete(BODY);
  const extra: RichBlock[] = [];
  for (const k of keys) {
    const v = vals[k];
    // A copy of the stars: this app's under "mood" (an older template could
    // have a text field with that key, which is shown), or an older app's in
    // its template's star field (see starsKeyOf).
    if (isStarsCopy(k, v) || (k === sk && starsLike(v))) continue;
    const f = fields.find((x) => x.key === k);
    const label = str(f?.label).trim() || k;
    if (typeof v === "number" && (f?.type === "rating" || k === MOOD)) {
      if (!(k === starKey && v === stars) && v > 0) extra.push(heading(label), para("★".repeat(Math.min(5, Math.round(v)))));
      continue;
    }
    extra.push(...valueBlocks(label, v));
  }
  const body = str(vals[BODY]);
  if (!extra.length) return body;
  const add = JSON.stringify(extra);
  return body.trim() ? appendRich(body, add) : add;
}

/** The fields of entry `r`'s template, with the older ones it replaced (none when it is gone). */
function entryFields(r: Row | null | undefined, templates: Row[]) {
  const t = storedFields(templates.find((x) => x.id === r?.template_id));
  return [...t, ...legacyOf(t)];
}

/**
 * The fields anyone edits entry `r` through: its template's, and the
 * template an older app opens it with (see olderAppTemplate).
 */
function knownFields(r: Row | null | undefined, templates: Row[]) {
  const o = storedFields(olderAppTemplate(r?.template_id, templates));
  return [...entryFields(r, templates), ...o, ...legacyOf(o)];
}

/**
 * Whether value `v` under key `k` may be a copy of the stars left under a
 * key no field edits any more (written for a template deleted on a device
 * with an older app - this app keeps such a template, see isArchived): a
 * star-like number (0-5) not under a field of `fields` (knownFields).
 * Whether it is such a copy or a number of its own cannot be told, so it is
 * neither put in the text by itself (a copy would end up there for good)
 * nor hidden: it is offered apart like a value added later (see splitEntry).
 */
function leftOver(k: string, v: unknown, fields: { key?: unknown }[]) {
  return k !== MOOD && k !== BODY && typeof v === "number" && starsLike(v) && !fields.some((f) => f.key === k);
}

/**
 * The other values of entry `r` its text takes in when an editor opens it:
 * otherValues without those offered apart from the start (leftOver).
 * Used by: features/diary/Diary.
 */
export function textValues(r: Row | null | undefined, templates: Row[]): Record<string, unknown> {
  const known = knownFields(r, templates);
  return Object.fromEntries(Object.entries(otherValues(r)).filter(([k, v]) => !leftOver(k, v, known)));
}

/**
 * Whether value `v` under key `k` is this app's copy of the stars: 1-5, 0 or
 * null under "mood". Anything else there (text, 7) is an older field's
 * value, kept like any other (an older app lets a field's type change).
 */
function isStarsCopy(k: string, v: unknown) {
  // 0 = stars cleared by an older app (tapping the current star sets 0).
  return k === MOOD && starsLike(v);
}

/**
 * The template an older app uses for template id `tid`: that one, else the
 * default one (no template, or one deleted since: deleting a template keeps
 * the entries written with it).
 */
function olderAppTemplate(tid: unknown, templates: Row[]): Row | undefined {
  // As an older app picks it: in the list order (sort, then id), whatever
  // order `templates` comes in, the first default (two can be after a sync:
  // made default on two devices), else the first.
  const inOrder = () => [...templates].sort(byListOrder);
  return (tid == null ? undefined : templates.find((x) => x.id === tid)) ?? inOrder().find((x) => x.is_default) ?? inOrder()[0];
}

/** The diary templates' list order: sort, then id (as both apps list them). */
export const byListOrder = (a: Row, b: Row) => (Number(a.sort) || 0) - (Number(b.sort) || 0) || Number(a.id) - Number(b.id);

/**
 * The key an older app reads and writes the stars under for template `tid`
 * (see olderAppTemplate), when not "mood": the template's first star field
 * (an older app takes the stars column from it on every save, so the entry
 * must hold the current stars there too) - in the older form, or kept by a
 * text template made from one (see templateFields). null otherwise.
 */
export function starsKeyOf(tid: unknown, templates: Row[]): string | null {
  const k = ratingKeyOf(storedFields(olderAppTemplate(tid, templates)));
  return k && k !== MOOD ? k : null;
}

/**
 * An entry's values other than its text and stars: an older entry's fields,
 * or values an older app wrote next to "body" (see isStarsCopy for "mood").
 */
export function otherValues(r: Row | null | undefined): Record<string, unknown> {
  return Object.fromEntries(Object.entries(storedValues(r)).filter(([k, v]) => k !== BODY && !isStarsCopy(k, v)));
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/**
 * An entry seen by an editor whose text took in the other values `shown`
 * (those it opened with): `text` = the body with those values under it (what
 * the editor holds), `late` = other values added or changed since (by an older
 * app on another device), `pending` = `late` as text ("" = none).
 * The editor never mixes `late` into its text by itself - doing that while the
 * user types could lose either side. Saves keep `late` in the entry as it is;
 * the diary shows `pending` apart, with a button to put it in the text.
 * Used by: features/diary/Diary.
 */
export function splitEntry(r: Row, shown: Record<string, unknown>, templates: Row[]) {
  const vals = storedValues(r);
  // The older app's copy of the stars is not a value of its own: saves rewrite it (see starsKeyOf).
  const sk = starsKeyOf(r.template_id, templates);
  const late = Object.fromEntries(
    Object.entries(otherValues(r)).filter(([k, v]) => !(k in shown && same(shown[k], v)) && !(k === sk && starsLike(v))),
  );
  const at = (v: Record<string, unknown>) => ({ ...r, values_json: JSON.stringify(v) });
  const text = entryBody(at(Object.fromEntries(Object.entries(vals).filter(([k]) => !(k in late)))), templates);
  return { text, late, pending: Object.keys(late).length ? entryBody(at(late), templates) : "" };
}

/**
 * `values_json` of stored entry `r` moved to template `tid`: unchanged, but
 * with its stars copied under the new template's own star field when an older
 * app reads them there (see starsKeyOf). Used by: features/diary/Diary.
 */
export function switchedValues(r: Row, tid: number | null, templates: Row[], moved?: string | null, movedText = ""): string {
  const vals = { ...storedValues(r) };
  if (moved) delete vals[moved];
  // The moved value's text goes under the stored text in the same write, so
  // the value is never gone from both places.
  if (movedText) {
    const body = typeof vals[BODY] === "string" ? (vals[BODY] as string) : "";
    vals[BODY] = body.trim() ? appendRich(body, movedText) : movedText;
  }
  // The old template's stars copy goes: under a template without that star
  // field it would read as a value of its own (shown as text).
  const old = starsKeyOf(r.template_id, templates);
  if (old && old !== starsKeyOf(tid, templates) && starsLike(vals[old])) delete vals[old];
  return JSON.stringify(withStarsCopy(vals, tid, entryStars(r), r.template_id, templates));
}

/**
 * The key of a value in stored entry `r` that is in the way of template
 * `tid`'s stars copy (a value of another kind under the key an older app
 * reads the stars from; see withStarsCopy), else null. Switching to `tid`
 * moves it into the text first (valueText), so the copy can take its place
 * without losing it. Used by: features/diary/Diary.
 */
export function starsSlotTaken(r: Row, tid: unknown, templates: Row[]): string | null {
  const sk = starsKeyOf(tid, templates);
  if (!sk) return null;
  const vals = storedValues(r);
  return vals[sk] != null && withStarsCopy(vals, tid, null, r.template_id, templates)[sk] === vals[sk] ? sk : null;
}

/** Whether the stored text ("body") of `r` holds `text`: all its lines, in a row, each whole (as plain text). */
export function bodyHolds(r: Row, text: string): boolean {
  const body = storedValues(r)[BODY];
  if (typeof body !== "string") return false;
  const have = richPlain(body).split("\n").map((l) => l.trim());
  const want = richPlain(text).split("\n").map((l) => l.trim()).filter(Boolean);
  if (!want.length) return true;
  return have.some((_, i) => want.every((w, j) => have[i + j] === w));
}

/** Value `key` of stored entry `r` as text under its label ("" when it shows nothing). */
export function valueText(r: Row, key: string, templates: Row[]): string {
  return entryBody({ ...r, mood: null, values_json: JSON.stringify({ [key]: storedValues(r)[key] }) }, templates);
}

/**
 * `vals` (written with template `from`) with `stars` copied under the star
 * field an older app reads for template `tid` (see starsKeyOf). A value
 * already under that key is overwritten only when it is stars too, i.e. that
 * key is a star field of `from` (as olderAppTemplate finds it);
 * anything else (text, or a number field of another template with the same
 * key) is kept. Used by: this file, features/diary/Diary.
 */
export function withStarsCopy(vals: Record<string, unknown>, tid: unknown, stars: number | null, from: unknown, templates: Row[]): Record<string, unknown> {
  const sk = starsKeyOf(tid, templates);
  if (!sk) return vals;
  if (vals[sk] != null) {
    const fields = storedFields(olderAppTemplate(from, templates));
    if (!starsLike(vals[sk]) || ![...fields, ...legacyOf(fields)].some((f) => f.key === sk && f.type === "rating")) return vals;
  }
  return { ...vals, [sk]: stars };
}

/**
 * `values_json` of an entry with this text and stars, keeping `other` (values
 * not taken into the text). An older field's value under "mood" in `other`
 * wins over the stars copy (the stars stay in the column), until it is taken in.
 */
export const entryValues = (body: string, mood: number | null, other: Record<string, unknown> = {}) => JSON.stringify({ [MOOD]: mood, ...other, [BODY]: body });

/**
 * The texts an entry holds, for previews and search hints: its body and any
 * other text value (anything not text is skipped).
 */
export function entryTexts(r: Row): string[] {
  const vals = storedValues(r);
  const body = typeof vals[BODY] === "string" ? [vals[BODY] as string] : [];
  return [...body, ...Object.entries(vals).filter(([k, x]) => k !== BODY && typeof x === "string" && !!x).map(([, x]) => x as string)];
}
