import { ReactNode, useId } from "react";
import { Seg as SegButtons } from "../../../components/ui";
import { useOptionSet } from "../../../lib/hooks";

/**
 * Small helpers shared by the widget files in this folder.
 * Widget settings (`cfg`) are stored as JSON, so every value is checked when
 * read: a missing or broken value falls back to the default.
 *
 * Used by: calendar, tasks, memo, ledger, goals, work (the widget files here).
 */

/** A number setting, or `d`. */
export const num = (v: unknown, d: number) => (typeof v === "number" && Number.isFinite(v) ? v : d);

/**
 * A setting that must be one of `items` (pairs of value and label), or `d`.
 * The `items` lists are the same ones the Config's buttons show, e.g.
 * pick(cfg.days, [[1, "오늘"], [7, "7일"]], 1).
 */
export function pick<T extends string | number>(v: unknown, items: readonly (readonly [T, string])[], d: T): T {
  return items.some(([k]) => k === v) ? (v as T) : d;
}

/** A list of option ids (filters), keeping only numbers. */
export const ids = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is number => typeof x === "number") : []);

/** The label of `v` in `items` ("" when unknown). */
export const labelOf = <T,>(items: readonly (readonly [T, string])[], v: T) => items.find(([k]) => k === v)?.[1] ?? "";

/** The faint one-line message a widget shows when it has nothing to list. */
export const Note = ({ children }: { children: ReactNode }) => <div className="w-empty">{children}</div>;

/**
 * A labelled block in a settings dialog (not a <label>: it holds buttons).
 * The caption names the block as a group, so a lone select inside is named too.
 */
export function F({ label, children }: { label: string; children: ReactNode }) {
  const id = useId();
  return (
    <div className="field" role="group" aria-labelledby={id}>
      <span className="field-label" id={id}>{label}</span>
      {children}
    </div>
  );
}

/** Toggle buttons in a settings dialog (they wrap when the dialog is narrow). */
export function Seg<T extends string | number>({ value, items, onChange }: { value: T; items: readonly (readonly [T, string])[]; onChange: (v: T) => void }) {
  return <SegButtons value={value} items={items} onChange={onChange} buttonType="button" style={{ flexWrap: "wrap" }} />;
}

/** An option set with its loading state (filters wait for it: no unfiltered flash). */
export const useOpts = useOptionSet;
