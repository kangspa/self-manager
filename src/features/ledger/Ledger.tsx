import { useEffect, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { db, Row } from "../../lib/api";
import { useChoice } from "../../lib/uiPrefs";
import { useLinkQuery } from "../../lib/links";
import { firstLive } from "../../lib/filters";
import { today } from "../../lib/date";
import { CountBadge, PageHeader, Tabs, toast } from "../../components/ui";
import { Icon } from "../../components/Icon";
import walletIcon from "@material-symbols/svg-400/rounded/account_balance_wallet.svg?raw";
import addIcon from "@material-symbols/svg-400/rounded/add.svg?raw";
import { OptionSetsButton } from "../settings/OptionsSection";
import { RuleLinksButton } from "./RuleLinks";
import { useLedgerOptions, usePendingCount } from "./ledgerShared";
import { ExpenseEditor } from "./ExpenseEditor";
import Expenses from "./Expenses";
import Lists from "./Lists";
import Dashboard from "./Dashboard";
import Subscriptions from "./Subscriptions";
import Inbox from "./Inbox";

/**
 * 가계부 page (route /ledger/<tab>, see app/App.tsx): the header (title and
 * page-wide buttons, drawn in the app header bar by PageHeader) plus five
 * tabs, each its own component in this folder:
 *   dashboard -> Dashboard      (totals for a period: by day/month, item, location, status)
 *   lists     -> Lists          (saved list templates; /ledger/lists/<template id>)
 *   list      -> Expenses       (지출 내역: expense list with range/filters/sort and exact totals)
 *   subs      -> Subscriptions  (recurring payments)
 *   inbox     -> Inbox          (payment notifications to turn into expenses)
 * The tab lives in the address, so links and the back button work; the last
 * tab seen is also remembered (synced pref "ledger.tab"), and a bare "/ledger"
 * opens it.
 *
 * The header is the same on every tab (선택값, 규칙 연결, 지출 추가), so it never
 * changes height when switching tabs. "지출 추가" always opens a new single
 * expense, and the expense editor for a row click (Expenses, Lists) or a link
 * "?edit=<id>" (lib/links link.expense) lives here too, so it works on any tab.
 */

type T = "dashboard" | "lists" | "list" | "subs" | "inbox";
const TABS: [T, string][] = [["dashboard", "대시보드"], ["lists", "리스트"], ["list", "지출 내역"], ["subs", "정기 결제"], ["inbox", "알림함"]];
const KEYS = TABS.map(([k]) => k);
/** An address segment, decoded; a malformed one ("%E0") reads as none instead of throwing. */
function segment(s: string | undefined) {
  if (!s) return undefined;
  try {
    return decodeURIComponent(s);
  } catch {
    return undefined;
  }
}

/** The ledger page; renders only the active tab's component. */
export default function Ledger() {
  const loc = useLocation();
  const nav = useNavigate();
  const parts = loc.pathname.split("/");
  const seg = parts[2] as T | undefined;
  const valid = !!seg && KEYS.includes(seg);
  // Coming back to 가계부 opens the tab seen last; a link to a tab opens that tab.
  const [last, setLast] = useChoice<T>("ledger.tab", KEYS, "dashboard");
  const tab: T = valid ? seg! : last;
  // A bare (or unknown) "/ledger/..." address moves to the remembered tab, keeping its query.
  useEffect(() => {
    if (!valid) nav(`/ledger/${last}${loc.search}`, { replace: true });
  }, [valid]);
  useEffect(() => {
    if (valid && seg !== last) setLast(seg!);
  }, [seg]);

  const o = useLedgerOptions();
  const [edit, setEdit] = useState<Partial<Row> | null>(null);
  const pending = usePendingCount();
  const blank = () => setEdit({ purchased_at: today(), status_id: firstLive(o.status) });
  // link.newExpense waits for the option sets: the new expense starts with the first status.
  const [wantNew, setWantNew] = useState(false);
  useEffect(() => {
    if (!wantNew || !o.ready) return;
    setWantNew(false);
    blank();
  }, [wantNew, o.ready]); // eslint-disable-line react-hooks/exhaustive-deps
  // link.expense(id) ("#/ledger/list?edit=<id>", a home widget row) opens that expense on any tab.
  useLinkQuery(valid ? loc.pathname : `/ledger/${last}`, (q) => {
    if (q.get("new")) return setWantNew(true);
    const id = Number(q.get("edit"));
    if (!id) return false;
    db.get("expenses", id).then(
      (r) => (r ? setEdit(r) : toast("지출을 찾을 수 없습니다 (지워졌을 수 있습니다)", "error")),
      (e) => toast(String(e), "error"),
    );
  });

  return (
    <div>
      {/* The same buttons on every tab (no tab adds its own through HeaderActions);
          on a phone they show only their icons (styles.css, the phone header rules). */}
      <PageHeader
        title="가계부"
        icon={<Icon svg={walletIcon} />}
        actions={
          <>
            <OptionSetsButton prefix="expense." />
            <RuleLinksButton />
            <button className="btn primary" aria-label="지출 추가" title="지출 추가" onClick={blank}>
              <Icon svg={addIcon} /> <span className="btn-label">지출 추가</span>
            </button>
          </>
        }
      />
      <Tabs<T> value={tab} onChange={(t) => nav(`/ledger/${t}`)} items={TABS.map(([k, label]) => [k, k === "inbox" ? <>{label}<CountBadge n={pending} what="확인할 알림" /></> : label] as const)} />
      {tab === "dashboard" && <Dashboard onEdit={setEdit} />}
      {tab === "lists" && <Lists tid={segment(parts[3])} onEdit={setEdit} />}
      {tab === "list" && <Expenses onEdit={setEdit} />}
      {tab === "subs" && <Subscriptions />}
      {tab === "inbox" && <Inbox />}
      {/* `key` makes React build a fresh dialog per expense instead of reusing the old form state. */}
      {edit && <ExpenseEditor key={edit.id ?? "new"} row={edit} onClose={() => setEdit(null)} />}
    </div>
  );
}
