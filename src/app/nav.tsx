import { ReactNode } from "react";
import { DailyIcon } from "../components/icons";

/**
 * The menus of the sidebar, in their default order: [address, icon, name].
 * The user can hide or reorder them (설정 › 일반, see navPrefs.ts).
 * The icon is usually an emoji string; ReactNode also allows a drawn icon component.
 * Settings is not listed here: it is reached from the bottom of the sidebar.
 * Used by: app/Sidebar, app/App (top bar title), features/settings/GeneralSection.
 */
export const NAV: [string, ReactNode, string][] = [
  ["/", "🏠", "홈"],
  ["/memos", "📝", "메모"],
  ["/tasks", "✅", "체크리스트"],
  ["/ledger", "💳", "가계부"],
  ["/goals", "🎯", "목표"],
  ["/diary", "📔", "일기"],
  ["/daily", <DailyIcon key="daily" />, "일일 관리"],
  ["/calendar", "🗓️", "일정"],
  ["/timetable", "⏰", "타임테이블"],
  ["/work", "💼", "업무"],
  ["/chat", "💬", "챗봇"],
];

/** The name shown in the phone's top bar for an address ("/ledger/subs" -> "가계부"). */
export function pageTitle(pathname: string) {
  if (pathname.startsWith("/settings")) return "설정";
  return NAV.find(([to]) => (to === "/" ? pathname === "/" : pathname.startsWith(to)))?.[2] ?? "";
}
