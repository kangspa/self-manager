import type { ParseRule, Row } from "../../lib/api";
import type { OptionItem } from "../../lib/hooks";
import { firstLive } from "../../lib/filters";
import { parseJson } from "../../lib/json";

/*
 * One notification app's settings (its notif_apps row): how its alerts are
 * read and which 설정값 (option values) an expense from it starts with.
 * Used by: features/ledger/RuleLinks (the rule dialog edits it),
 * features/ledger/Inbox ("지출로 등록" fills the editor with it).
 */

/**
 * notif_apps.rule_json: the parsing rule Rust reads (ParseRule = notif.rs
 * `Rule`) plus `item_id` / `status_id`, the 품목 / 상태 option an expense
 * from this app starts with (Rust ignores them). The 결제 위치 has its own
 * column, notif_apps.location_id. No parsing fields = the app's built-in rule
 * (bank presets), or the automatic reading for other apps.
 */
export type NotifRule = ParseRule & {
  item_id?: number | null;
  status_id?: number | null;
};

/** The parsing fields of a rule (everything but the 자동 입력값). */
export const PARSE_KEYS = ["match_regex", "include", "exclude", "amount_regex", "name_source", "name_regex", "date_source", "date_regex"] as const;

// "" and the automatic choices count as not set (as notif.rs is_custom).
const norm = (k: (typeof PARSE_KEYS)[number], v: string | undefined) => {
  const t = (v ?? "").trim();
  return (k === "name_source" || k === "date_source") && t === "auto" ? "" : t;
};

/** True when `rule` sets any parsing field (then it is used instead of the built-in rule). */
export const isCustom = (rule: ParseRule) => PARSE_KEYS.some((k) => norm(k, rule[k]) !== "");

/** True when the two rules read notifications the same way. */
export const sameParse = (a: ParseRule, b: ParseRule) => PARSE_KEYS.every((k) => norm(k, a[k]) === norm(k, b[k]));

/** `rule` without its parsing fields (back to the built-in / automatic reading). */
export const withoutParse = (rule: NotifRule): NotifRule => {
  const r: NotifRule = { ...rule };
  for (const k of PARSE_KEYS) delete r[k];
  delete r.title_one_line;
  return r;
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
