import { useEffect, useRef } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { useChoice } from "../../lib/uiPrefs";
import { PageHeader, Tabs } from "../../components/ui";
import { OptionSetsButton } from "../settings/OptionsSection";
import Expenses from "./Expenses";
import Dashboard from "./Dashboard";
import Subscriptions from "./Subscriptions";
import Inbox from "./Inbox";

type T = "list" | "dashboard" | "subs" | "inbox";

export default function Ledger() {
  const loc = useLocation();
  const nav = useNavigate();
  const tab = (loc.pathname.split("/")[2] || "list") as T;
  // Coming back to 가계부 opens the tab seen last; a link to a tab opens that tab.
  const [last, setLast] = useChoice<T>("ledger.tab", ["list", "dashboard", "subs", "inbox"], "list");
  const entry = useRef<T | null>(loc.pathname === "/ledger" && last !== "list" ? last : null);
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
      <PageHeader title="가계부" icon="💳" actions={<OptionSetsButton prefix="expense." />} />
      <Tabs<T> value={tab} onChange={(t) => nav(t === "list" ? "/ledger" : `/ledger/${t}`)} items={[["list", "지출 내역"], ["dashboard", "대시보드"], ["subs", "정기 결제"], ["inbox", "알림함"]]} />
      {tab === "list" && <Expenses />}
      {tab === "dashboard" && <Dashboard />}
      {tab === "subs" && <Subscriptions />}
      {tab === "inbox" && <Inbox />}
    </div>
  );
}
