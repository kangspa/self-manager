import { calendarWidgets } from "./calendar";
import { dailyWidgets } from "./daily";
import { diaryWidgets } from "./diary";
import { goalWidgets } from "./goals";
import { ledgerWidgets } from "./ledger";
import { memoWidgets } from "./memo";
import { taskWidgets } from "./tasks";
import type { WidgetDef } from "./types";
import { workWidgets } from "./work";

export type { Cfg, ConfigProps, ViewProps, WidgetDef } from "./types";

/**
 * The widget registry: the one place the home screen looks up widget kinds.
 * Each feature's widget file exports its own list; they are joined here.
 *
 * Used by: features/home/Home.tsx (DEFS, defOf), WidgetFrame.tsx and
 * HomeDialogs.tsx (types).
 */

/**
 * Every kind of home widget, in the order the "위젯 추가" dialog lists them.
 * To add a widget: write its View (and Config) in the file of its menu,
 * add a WidgetDef to that file's list, and it appears here.
 */
export const DEFS: WidgetDef[] = [...memoWidgets, ...taskWidgets, ...calendarWidgets, ...ledgerWidgets, ...goalWidgets, ...workWidgets, ...dailyWidgets, ...diaryWidgets];

/** The kind of a stored widget (undefined for one from a newer version of the app). */
export const defOf = (type: string) => DEFS.find((d) => d.type === type);
