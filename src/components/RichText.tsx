import { lazy, Suspense } from "react";
import type { RichHandle, RichOwner } from "./RichEditor";
import { richPlain } from "../lib/rich";

// The editor is large; it loads the first time a note is opened, not at start.
const RichEditor = lazy(() => import("./RichEditor"));

export type { RichHandle, RichOwner };

/**
 * Notion-style text field (see RichEditor). This thin wrapper is what pages
 * import: it shows the stored value as plain text until the editor's code has
 * loaded, then swaps in the real editor with the same props.
 * Used by: most editors in features/ (memos, tasks, diary, goals, work, ledger, ...).
 */
export function RichText(props: {
  value: string;
  onChange: (v: string) => void;
  owner?: RichOwner;
  ensureOwner?: () => Promise<RichOwner>;
  onAiNote?: () => Promise<number>;
  toolbar?: boolean;
  placeholder?: string;
  editable?: boolean;
  autoFocus?: boolean;
  handle?: (h: RichHandle | null) => void;
}) {
  return (
    <Suspense fallback={<div className="rich rich-loading">{richPlain(props.value) || <span className="faint">{props.placeholder ?? ""}</span>}</div>}>
      <RichEditor {...props} />
    </Suspense>
  );
}
