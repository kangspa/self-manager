import type { ComponentType } from "react";

/**
 * What every home widget is made of. Each widget file (memo.tsx, ledger.tsx, ...)
 * exports a list of these; index.ts puts them together in the order of the
 * "위젯 추가" dialog.
 *
 * Used by: every file in this folder, and (through index.ts) Home.tsx,
 * WidgetFrame.tsx and HomeDialogs.tsx.
 */
/** A widget's settings as stored (JSON): read each value with num/pick/ids from shared.tsx. */
export type Cfg = Record<string, unknown>;
/** What a widget's View gets: its settings and its current size in grid cells. */
export type ViewProps = { cfg: Cfg; w: number; h: number };
/** What a widget's Config gets: the draft settings and `set` to change some keys. */
export type ConfigProps = { cfg: Cfg; set: (patch: Cfg) => void };

/**
 * A kind of home widget. A tap opens `path` (or the row's own `data-go` link);
 * `Config`, when there is one, is what "설정값 변경" edits.
 */
export type WidgetDef = {
  /** Stored in the layout: never rename one, or saved widgets become unknown. */
  type: string;
  icon: string;
  label: string;
  desc: string;
  /** Size when added, in cells. */
  size: [number, number];
  /** The page a tap opens (an app route such as "/memos" or a link.* address). */
  path: (cfg: Cfg) => string;
  /** Runs right before opening `path` (e.g. which tab the page opens on). */
  onOpen?: (cfg: Cfg) => void;
  /** A short note beside the label (the period shown, ...). */
  note?: (cfg: Cfg) => string;
  /** Draws the widget's content inside its frame. */
  View: ComponentType<ViewProps>;
  /** The settings form (none: the menu has no 설정값 변경). */
  Config?: ComponentType<ConfigProps>;
};
