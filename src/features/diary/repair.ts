import { useEffect, useState } from "react";
import { db, isRowChanged, onChange, Row } from "../../lib/api";
import { writeOwner } from "../../lib/failedWrites";
import { flushAllSaves } from "../../lib/hooks";
import { toast } from "../../components/ui";
import { byListOrder, isArchived } from "./template";

/**
 * Runs repairDiaryTemplates once per state of the templates (`rows`) and of
 * the synced data: when first seen in this app session, whenever the
 * templates change, and after every sync - not on every visit.
 */
export function useTemplateRepair(rows: Row[]) {
  const key = rows.map((t) => `${t.id}:${t.is_default ? 1 : 0}:${t.sort}:${t.fields_json}`).join("|");
  const [synced, setSynced] = useState(syncs);
  useEffect(() => onChange((t) => t === "*" && setSynced(syncs)), []);
  useEffect(() => {
    // Read before the run: a sync during it makes this state stale again.
    const state = `${syncs}|${key}`;
    if (!rows.length || state === doneState) return;
    repairDiaryTemplates().then(
      () => void (doneState = state),
      (e) => toast(String(e), "error"),
    );
  }, [key, synced]); // eslint-disable-line react-hooks/exhaustive-deps
}

// Syncs seen (the whole DB replaced: notifyChange("*")), counted from when
// this module loads - before that, nothing was repaired yet anyway.
let syncs = 0;
onChange((t) => void (t === "*" && syncs++));
// The state (syncs|templates key) last repaired.
let doneState: string | null = null;

// Puts the diary templates right again after changes made on two devices at
// once (a sync merges both): two templates marked default (기본으로 on each),
// or an archived one (see template.ts isArchived) marked default: the first
// in the list order that is not archived stays default - the one both apps
// already use (see template.ts olderAppTemplate) - and the others are
// unmarked. Diary entries are never written here (nor by any template
// change): a write to an entry another device edits offline could cost that
// edit when the two are merged.
// One transaction; it writes nothing when nothing is wrong, so running it
// again (on every template change seen) is safe.
// Used by: features/diary/Diary, features/settings/TemplateSections.

let running: Promise<void> | null = null;
let again: Promise<void> | null = null;

export function repairDiaryTemplates(): Promise<void> {
  // One at a time. A call while one runs gets one more run after it (that
  // run may have read the templates before the change this call is for);
  // further calls meanwhile share that next run.
  if (running) {
    again ??= running.catch(() => undefined).then(() => {
      again = null;
      return repairDiaryTemplates();
    });
    return again;
  }
  running = retrying(run).finally(() => (running = null));
  return running;
}

/**
 * Runs `work` (read, work out, one db.bulk with `expect`) again from a fresh
 * read when a row changed in between (sync, a save in another window), up to
 * 5 times.
 */
export async function retrying<T>(work: () => Promise<T>): Promise<T> {
  const owner = writeOwner(true);
  for (let i = 0; ; i++) {
    const t = owner.start();
    try {
      const r = await work();
      t.ok();
      return r;
    } catch (e) {
      t.fail(e);
      if (!isRowChanged(e) || i >= 4) throw e;
    }
  }
}

async function run() {
  // A diary edit still waiting to be saved goes in first; one saved later
  // makes the write below fail (expect) and the work start again.
  await flushAllSaves();
  const before = await db.list("diary_templates");
  const defaults = [...before].sort(byListOrder).filter((t) => t.is_default);
  const keep = defaults.find((t) => !isArchived(t));
  const ops: Parameters<typeof db.bulk>[0] = defaults
    .filter((t) => t !== keep)
    .map((t) => ({ table: "diary_templates" as const, row: { id: t.id, is_default: 0 }, expect: { is_default: t.is_default, fields_json: t.fields_json, sort: t.sort } }));
  if (ops.length) await db.bulk(ops);
}
