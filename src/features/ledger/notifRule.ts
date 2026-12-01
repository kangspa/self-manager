import type { Row } from "../../lib/api";
import type { OptionItem } from "../../lib/hooks";
import { firstLive } from "../../lib/filters";
import { parseJson } from "../../lib/json";

/*
 * One notification app's settings (its notif_apps row): how its alerts are
 * read and which 설정값 (option values) an expense from it starts with.
 * Used by: features/settings/NotifSection (the rule dialog edits it),
 * features/ledger/Inbox ("지출로 등록" fills the editor with it).
 */

/**
 * notif_apps.rule_json. The first five fields are the parsing rule Rust reads
 * (notif.rs `Rule`): comma-separated include/exclude keywords, regexes for the
 * amount and the expense name, and where the name comes from
 * ("auto" | "title" | "text" | "regex"). `item_id` / `status_id` are the
 * 항목 / 상태 option an expense from this app starts with; Rust ignores them.
 * (The 결제 위치 has its own column, notif_apps.location_id.)
 */
export type NotifRule = {
  include?: string;
  exclude?: string;
  amount_regex?: string;
  name_regex?: string;
  name_source?: string;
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
 * "+ 지출 추가") and the others stay empty.
 */
export function startValues(app: Row | undefined, o: { loc: OptionItem[]; item: OptionItem[]; status: OptionItem[] }) {
  const rule = ruleOf(app);
  return {
    location_id: usable(app?.location_id, o.loc),
    item_id: usable(rule.item_id, o.item),
    status_id: usable(rule.status_id, o.status) ?? firstLive(o.status),
  };
}
