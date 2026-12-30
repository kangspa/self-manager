import { BlockNoteEditor } from "@blocknote/core";
import { newBlockId, RichBlock, uniqueIds } from "../lib/rich";
import { schema } from "./richSchema";

// Reads stored blocks for the rich-text editor (components/RichEditor), and
// keeps those it cannot hold so that saving gives them back intact.

// A stored block this editor cannot hold (a type it does not have, children
// that are not blocks, or one it fails to load): kept as its stored JSON in a
// code block, so nothing of it is lost and every other block opens as it is.
// It keeps the block's id: to mergeDocs it is the same block, unchanged, so a
// merge with a value from outside keeps the original there, not neither.
const isObj = (b: unknown): b is RichBlock => !!b && typeof b === "object" && !Array.isArray(b);
// The code block has the stored block's id (one without gets a new one, put
// in the stored JSON too) and the language HELD: see restoreHeld.
const HELD = "selfmanager-held";
const asCode = (b: unknown): RichBlock => {
  const had = isObj(b) && typeof (b as { id?: unknown }).id === "string";
  const orig = isObj(b) && !had ? { ...b, id: newBlockId() } : b;
  const id = isObj(orig) ? (orig as { id: string }).id : null;
  return { ...(id ? { id } : {}), type: "codeBlock", props: { language: HELD }, content: [{ type: "text", text: JSON.stringify(orig), styles: {} }] } as RichBlock;
};
const codeText = (b: RichBlock) =>
  Array.isArray(b.content) ? b.content.map((c) => (isObj(c) && typeof (c as { text?: unknown }).text === "string" ? (c as { text: string }).text : "")).join("") : "";
// A block held as a code block (asCode) is written back as the block its
// text holds - so a newer app that knows its type gets it back intact when
// an edit elsewhere in the text is saved here. Told only from the block
// itself (no state shared between editors: a diary day started from a
// template has the template's block ids too): a code block marked HELD
// (kept through copy and paste, which gives the block a new id) or with the
// id of the block its text holds, whose text is one block's JSON. It comes
// back with the code block's id (a pasted copy must not repeat the
// original's). Edited into anything else, it stays the code block it now is.
// The blocks under the code block are its children (see fitBlocks); one held
// whole (its children in the JSON: none, or not a list) gets any nested
// under it here (Tab, a drag) after its own, or after it when not a list.
const heldBlock = (b: RichBlock): RichBlock | null => {
  const id = (b as { id?: unknown }).id;
  if (b.type !== "codeBlock" || typeof id !== "string") return null;
  try {
    const o = JSON.parse(codeText(b));
    if (!isObj(o) || typeof o.type !== "string") return null;
    const marked = (b.props as { language?: unknown } | undefined)?.language === HELD;
    return marked || (o as { id?: unknown }).id === id ? ({ ...o, id } as RichBlock) : null;
  } catch {
    return null; // not JSON: an ordinary code block
  }
};
export function restoreHeld(bs: RichBlock[]): unknown[] {
  return bs.flatMap((b): unknown[] => {
    const kids = b.children?.length ? restoreHeld(b.children) : [];
    const o = heldBlock(b);
    if (!o) return [kids.length ? { ...b, children: kids } : b];
    if (!kids.length) return [o];
    const own: unknown = o.children;
    if (own == null) return [{ ...o, children: kids }];
    return Array.isArray(own) ? [{ ...o, children: [...own, ...kids] }] : [o, ...kids];
  });
}
// The blocks with every one this editor cannot hold (and, with `opens`, every
// top-level one that fails to load) turned into a code block, at any depth.
// A held block's children stay blocks of their own under its code block
// (editable, and anything nested there later stays a block too); only the
// block itself goes into the JSON.
const fitBlocks = (bs: unknown[], opens?: (b: RichBlock) => boolean): RichBlock[] =>
  bs.map((b) => {
    if (!isObj(b) || typeof b.type !== "string") return asCode(b);
    if (b.children != null && !Array.isArray(b.children)) return asCode(b);
    if (b.type in schema.blockSchema) {
      const x = b.children?.length ? { ...b, children: fitBlocks(b.children) } : b;
      if (!opens || opens(x)) return x;
    }
    if (!b.children?.length) return asCode(b);
    const { children, ...self } = b;
    return { ...asCode(self), children: fitBlocks(children, opens) };
  });
// The blocks of a stored value as this editor opens them (see fitBlocks), or
// null when it is text / markdown - the same test at the top level as
// parseBlocks, but lenient below it: a broken nested block does not turn the
// whole value into raw text. An id already in `taken` (the document a value
// is added to) or repeated in it gets a new one (see uniqueIds).
export const editorBlocks = (v: string, opens?: (b: RichBlock) => boolean, taken?: Set<string>): RichBlock[] | null => {
  const t = v.trim();
  if (!t.startsWith("[")) return null;
  let raw: unknown;
  try {
    raw = JSON.parse(t);
  } catch {
    return null;
  }
  if (!Array.isArray(raw) || !raw.every((b) => isObj(b) && typeof b.type === "string")) return null;
  return fitBlocks(uniqueIds(raw as unknown[], taken), opens);
};
// Whether the editor can load this one block (about 1 ms each: only tried
// after a value failed to go in - see RichEditor and put - and on an append).
export const loads = (b: RichBlock) => {
  try {
    BlockNoteEditor.create({ schema, initialContent: [b] as never });
    return true;
  } catch {
    return false;
  }
};
