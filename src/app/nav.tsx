import { ReactNode } from "react";
import { DailyIcon } from "../components/icons";
import { Icon } from "../components/Icon";
import homeIcon from "@material-symbols/svg-400/rounded/home.svg?raw";
import memoIcon from "@material-symbols/svg-400/rounded/sticky_note_2.svg?raw";
import checklistIcon from "@material-symbols/svg-400/rounded/checklist.svg?raw";
import walletIcon from "@material-symbols/svg-400/rounded/account_balance_wallet.svg?raw";
import flagIcon from "@material-symbols/svg-400/rounded/flag.svg?raw";
import diaryIcon from "@material-symbols/svg-400/rounded/auto_stories.svg?raw";
import calendarIcon from "@material-symbols/svg-400/rounded/calendar_month.svg?raw";
import scheduleIcon from "@material-symbols/svg-400/rounded/schedule.svg?raw";
import workIcon from "@material-symbols/svg-400/rounded/work.svg?raw";
import chatIcon from "@material-symbols/svg-400/rounded/forum.svg?raw";

// One size for every menu icon, so the sidebar column (.nav-icon, 20px wide)
// and the header's page icon line up the same way for all menus.
const NAV_ICON_SIZE = 20;
const navIcon = (svg: string) => <Icon svg={svg} size={NAV_ICON_SIZE} />;

/**
 * The menus of the sidebar, in their default order: [address, icon, name].
 * The user can hide or reorder them (설정 › 일반, see navPrefs.ts).
 * The icons are Material Symbols (components/Icon) or a drawn icon component
 * (일일 관리), never emoji.
 * Settings is not listed here: it is reached from the bottom of the sidebar.
 * Used by: app/Sidebar, app/App (header title), features/settings/GeneralSection.
 */
export const NAV: [string, ReactNode, string][] = [
  ["/", navIcon(homeIcon), "홈"],
  ["/memos", navIcon(memoIcon), "메모"],
  ["/tasks", navIcon(checklistIcon), "체크리스트"],
  ["/ledger", navIcon(walletIcon), "가계부"],
  ["/goals", navIcon(flagIcon), "목표"],
  ["/diary", navIcon(diaryIcon), "일기"],
  ["/daily", <DailyIcon key="daily" size={NAV_ICON_SIZE} />, "일일 관리"],
  ["/calendar", navIcon(calendarIcon), "일정"],
  ["/timetable", navIcon(scheduleIcon), "타임테이블"],
  ["/work", navIcon(workIcon), "업무"],
  ["/chat", navIcon(chatIcon), "챗봇"],
];

const navOf = (pathname: string) => NAV.find(([to]) => (to === "/" ? pathname === "/" : pathname.startsWith(to)));

/** The menu name the header shows for an address when the page has no PageHeader ("/goals/3" -> "목표"). */
export function pageTitle(pathname: string) {
  if (pathname.startsWith("/settings")) return "설정";
  return navOf(pathname)?.[2] ?? "";
}

/** The menu icon for an address (with pageTitle). */
export function pageIcon(pathname: string): ReactNode {
  return pathname.startsWith("/settings") ? null : navOf(pathname)?.[1];
}
