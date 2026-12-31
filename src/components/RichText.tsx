import { Suspense, useContext } from "react";
import type { RichHandle, RichOwner } from "./RichEditor";
import { preloadable } from "../lib/preload";
import { richPlain } from "../lib/rich";
import { FormTouch } from "./ui";

// The editor is large, so it is not part of the start bundle: app/App fetches it
// last, when the app is idle. A note opened after that is drawn with the editor
// at once; one opened before shows its plain text meanwhile.
const RichEditor = preloadable(() => import("./RichEditor"));
export const preloadEditor = RichEditor.preload;

export type { RichHandle, RichOwner };

/**
 * Notion-style text field (see RichEditor). This thin wrapper is what pages
 * import: until the editor's code has loaded it shows the stored value as plain
 * text (placed like the editor's), then swaps in the real editor.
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
  autoFocus?: boolean | "end";
  handle?: (h: RichHandle | null) => void;
}) {
  const touch = useContext(FormTouch);
  return (
    <Suspense fallback={<div className="rich rich-loading">{richPlain(props.value) || <span className="faint">{props.placeholder ?? ""}</span>}</div>}>
      <RichEditor {...props} onChange={(v) => { touch(); props.onChange(v); }} />
    </Suspense>
  );
}
