import type { Row } from "../../lib/api";
import type { OptionItem } from "../../lib/hooks";
import { firstLive } from "../../lib/filters";
import { parseJson } from "../../lib/json";

/*
 * One notification app's settings (its notif_apps row): which 설정값 (option
 * values) an expense from it starts with. How alerts are read is built in
 * (src-tauri/src/notif.rs `read`: a rule per checked bank, see bankPresets,
 * and a default rule for the rest), not set here.
 * Used by: features/ledger/RuleLinks (the 규칙 연결 dialog edits it),
 * features/ledger/Inbox ("지출로 등록" fills the editor with it).
 */

/**
 * notif_apps.rule_json: `item_id` / `status_id`, the 품목 / 상태 option an
 * expense from this app starts with (Rust ignores the JSON). The 결제 위치 has
 * its own column, notif_apps.location_id. Rows saved by 0.3.4 and earlier may
 * also hold parsing fields from per-app rules; they are no longer read, and
 * the dialog drops them on save.
 */
export type NotifRule = {
  item_id?: number | null;
  status_id?: number | null;
};

export const ruleOf = (app: Row | undefined): NotifRule => {
  const r = parseJson<unknown>(app?.rule_json, {});
  return r && typeof r === "object" ? (r as NotifRule) : {};
};

/** `id` when it is still a usable option of `options` (not deleted or archived), else null. */
const usable = (id: number | null | undefined, options: OptionItem[]) => (id != null && options.some((o) => o.id === id && !o.archived) ? id : null);

/**
 * The 결제 위치 / 항목 / 상태 an expense from `app` starts with. `o` = the
 * ledger's option lists (useLedgerOptions). Without an app setting (or when
 * its option was deleted or archived), 상태 is the first status in use (as for
 * "지출 추가") and the others stay empty.
 */
export function startValues(app: Row | undefined, o: { loc: OptionItem[]; item: OptionItem[]; status: OptionItem[] }) {
  const rule = ruleOf(app);
  return {
    location_id: usable(app?.location_id, o.loc),
    item_id: usable(rule.item_id, o.item),
    status_id: usable(rule.status_id, o.status) ?? firstLive(o.status),
  };
}
