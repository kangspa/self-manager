import { useEffect, useRef } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { useChoice } from "../../lib/uiPrefs";
import { PageHeader, Tabs } from "../../components/ui";
import { Icon } from "../../components/Icon";
import walletIcon from "@material-symbols/svg-400/rounded/account_balance_wallet.svg?raw";
import { OptionSetsButton } from "../settings/OptionsSection";
import { RuleLinksButton } from "./RuleLinks";
import Expenses from "./Expenses";
import Dashboard from "./Dashboard";
import Subscriptions from "./Subscriptions";
import Inbox from "./Inbox";

/**
 * 가계부 page (route /ledger and /ledger/<tab>, see app/App.tsx): the header
 * (title and page-wide buttons, drawn in the app header bar by PageHeader)
 * plus four tabs, each its own component in this folder:
 *   list      -> Expenses       (expense list with range/filters/sort and exact totals)
 *   dashboard -> Dashboard      (totals for a period: by day/month, item, location, status)
 *   subs      -> Subscriptions  (recurring payments)
 *   inbox     -> Inbox          (payment notifications to turn into expenses)
 * The tab lives in the address, so links and the back button work; the last
 * tab seen is also remembered (synced pref "ledger.tab").
 */

type T = "list" | "dashboard" | "subs" | "inbox";

/** The ledger page; renders only the active tab's component. */
export default function Ledger() {
  const loc = useLocation();
  const nav = useNavigate();
  const tab = (loc.pathname.split("/")[2] || "list") as T;
  // Coming back to 가계부 opens the tab seen last; a link to a tab opens that tab.
  const [last, setLast] = useChoice<T>("ledger.tab", ["list", "dashboard", "subs", "inbox"], "list");
  // `entry` = the tab we are redirecting to on a bare "/ledger" visit. Until the
  // address reaches it, `tab` still reads "list" and must not overwrite `last`.
  const entry = useRef<T | null>(loc.pathname === "/ledger" && last !== "list" ? last : null);
  // Runs once on open (empty dependency list).
  useEffect(() => {
    if (entry.current) nav(`/ledger/${entry.current}`, { replace: true });
  }, []);
  useEffect(() => {
    if (entry.current && tab !== entry.current) return; // still on the way there
    entry.current = null;
    setLast(tab);
  }, [tab]);
  return (
    <div>
      {/* Page-wide buttons go here; each tab adds its own (e.g. "지출 추가") through HeaderActions. */}
      <PageHeader title="가계부" icon={<Icon svg={walletIcon} />} actions={<><OptionSetsButton prefix="expense." /><RuleLinksButton /></>} />
      <Tabs<T> value={tab} onChange={(t) => nav(t === "list" ? "/ledger" : `/ledger/${t}`)} items={[["list", "지출 내역"], ["dashboard", "대시보드"], ["subs", "정기 결제"], ["inbox", "알림함"]]} />
      {tab === "list" && <Expenses />}
      {tab === "dashboard" && <Dashboard />}
      {tab === "subs" && <Subscriptions />}
      {tab === "inbox" && <Inbox />}
    </div>
  );
}
