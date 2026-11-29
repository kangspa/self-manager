import type { ComponentType } from "react";

/**
 * What every home widget is made of. Each widget file (memo.tsx, ledger.tsx, ...)
 * exports a list of these; index.ts puts them together in the order of the
 * "위젯 추가" dialog.
 */
export type Cfg = Record<string, unknown>;
export type ViewProps = { cfg: Cfg; w: number; h: number };
export type ConfigProps = { cfg: Cfg; set: (patch: Cfg) => void };

/**
 * A kind of home widget. A tap opens `path` (or the row's own `data-go` link);
 * `Config`, when there is one, is what "설정값 변경" edits.
 */
export type WidgetDef = {
  type: string;
  icon: string;
  label: string;
  desc: string;
  /** Size when added, in cells. */
  size: [number, number];
  path: (cfg: Cfg) => string;
  /** Runs right before opening `path` (e.g. which tab the page opens on). */
  onOpen?: (cfg: Cfg) => void;
  /** A short note beside the label (the period shown, ...). */
  note?: (cfg: Cfg) => string;
  View: ComponentType<ViewProps>;
  Config?: ComponentType<ConfigProps>;
};
