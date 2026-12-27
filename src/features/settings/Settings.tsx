import { useEffect } from "react";
import { useChoice } from "../../lib/uiPrefs";
import { useLocation, useNavigate } from "react-router-dom";
import { PageHeader, Tabs } from "../../components/ui";
import { Icon } from "../../components/Icon";
import settingsIcon from "@material-symbols/svg-400/rounded/settings.svg?raw";
import GeneralSection from "./GeneralSection";
import SyncSection from "./SyncSection";
import OptionsSection from "./OptionsSection";
import NotifSection from "./NotifSection";
import { DailySection, DiarySection } from "./TemplateSections";
import AiSection from "./AiSection";

// The 설정 (settings) page, route /settings: a tab bar over the sections,
// each in its own file in this folder. The open tab is mirrored in the
// address hash (/settings#ai), so other pages can link to one section
// (e.g. the chat page's "설정 › AI 모델" link). A tab's own add button (the
// 일기 템플릿 tab's "템플릿 추가") goes to the app header via HeaderActions.
// Opened by: app/App (lazy route).

/** Tab ids; each is also the hash that opens it. */
type T = "general" | "sync" | "options" | "notif" | "diary" | "daily" | "ai";
// 알림 가계부 is on the PC too: notifications are read on the phone, but the
// 규칙 연결 of each app (synced) can be checked and changed anywhere.
const TABS: [T, string][] = [["general", "일반"], ["sync", "백업·동기화"], ["options", "선택값 관리"], ["notif", "알림 가계부"], ["diary", "일기 템플릿"], ["daily", "일일 관리 항목"], ["ai", "AI 모델"]];

/** The settings page: header, tabs, and the selected section (only that one is mounted). */
export default function Settings() {
  const loc = useLocation();
  const nav = useNavigate();
  const fromHash = loc.hash.replace("#", "") as T;
  // A link to a section (#sync, ...) opens it; otherwise the section last open
  // (useChoice: a synced preference limited to the listed values).
  const [tab, setTab] = useChoice<T>("settings.tab", TABS.map(([k]) => k), "general");
  const linked = TABS.some(([k]) => k === fromHash);
  useEffect(() => {
    if (linked && fromHash !== tab) setTab(fromHash);
  }, [fromHash]);
  // The address decides already in the first draw; the effect above only
  // remembers it (else the last open tab would show for a moment).
  const shown = linked ? fromHash : tab;
  return (
    <div>
      <PageHeader title="설정" icon={<Icon svg={settingsIcon} />} />
      <Tabs<T> value={shown} onChange={(t) => { setTab(t); nav(`/settings#${t}`, { replace: true }); }} items={TABS} label="설정 항목" />
      {shown === "general" && <GeneralSection />}
      {shown === "sync" && <SyncSection />}
      {shown === "options" && <OptionsSection />}
      {shown === "notif" && <NotifSection />}
      {shown === "diary" && <DiarySection />}
      {shown === "daily" && <DailySection />}
      {shown === "ai" && <AiSection />}
    </div>
  );
}
