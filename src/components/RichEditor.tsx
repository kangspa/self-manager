import "@blocknote/mantine/style.css";
import { Component, lazy, ReactNode, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { ko } from "@blocknote/core/locales";
import { BlockNoteEditor, BlockNoteSchema, createExtension, defaultBlockSpecs, defaultStyleSpecs, filterSuggestionItems, insertOrUpdateBlockForSlashMenu } from "@blocknote/core";
import { SuggestionMenu } from "@blocknote/core/extensions";
import { BlockNoteView } from "@blocknote/mantine";
import { Plugin, Selection } from "prosemirror-state";
import type { Node as PmNode } from "prosemirror-model";
import { createReactBlockSpec, FormattingToolbar, FormattingToolbarController, FormattingToolbarProps, getDefaultReactSlashMenuItems, getFormattingToolbarItems, SuggestionMenuController, useCreateBlockNote } from "@blocknote/react";
import { api, Attachment, onChange as onDbChange, Table } from "../lib/api";
import { userWrite } from "../lib/failedWrites";
import { ATT_SCHEME, blockIds, fileBlock, inlineText, newBlockId, parseBlocks, registerInserter, RichBlock, richPlain, uniqueIds } from "../lib/rich";
import { pastedSpaces, pasteMarkdown, readMarkdown } from "./richMarkdown";
import { safeInsets } from "../lib/safeArea";
import { useDarkTheme } from "../lib/theme";
import { RadiusSlider } from "./RadiusSlider";
import { AttachmentEditor, fmtSize, saveAndOpen } from "./Attachments";
import { toast, useEscLayer } from "./ui";
import { ColorDialog } from "./ColorField";
import { isHex, usePalette } from "../lib/colors";
import { Icon } from "./Icon";
import boldIcon from "@material-symbols/svg-400/rounded/format_bold.svg?raw";
import italicIcon from "@material-symbols/svg-400/rounded/format_italic.svg?raw";
import underlineIcon from "@material-symbols/svg-400/rounded/format_underlined.svg?raw";
import strikeIcon from "@material-symbols/svg-400/rounded/format_strikethrough.svg?raw";
import codeIcon from "@material-symbols/svg-400/rounded/code.svg?raw";
import attachIcon from "@material-symbols/svg-400/rounded/attach_file.svg?raw";
import micIcon from "@material-symbols/svg-400/rounded/mic.svg?raw";

/*
 * The rich-text editor itself, built on the BlockNote library (a Notion-like
 * block editor). Pages never import this file directly: they use
 * components/RichText, which loads it lazily (it is big).
 *
 * Flow:
 *   open   the stored string -> blocks (lib/rich parseBlocks; old markdown is
 *          converted on screen but not saved until the user edits)
 *   edit   every change -> emit() -> onChange(JSON string, or "" when empty);
 *          the caller saves it (usually through useAutosave)
 *   files  dropped/pasted/toolbar files are uploaded as attachments of `owner`
 *          and stored in the text as "sm-att://<id>"; resolveFileUrl maps that
 *          id to this device's local copy when shown
 *   outside change  a new `value` from sync replaces the content, unless the
 *          user is typing in this editor right now
 * Extra block type: "aiNote" (an AI meeting note shown inside the text).
 */

/** The record a text belongs to: files placed in it become that record's attachments. */
export type RichOwner = { table: Table; id: number };

type Props = {
  value: string;
  onChange: (v: string) => void;
  /** The record files put into the text belong to (they become its attachments). */
  owner?: RichOwner;
  /** Creates the record on the first file when it doesn't exist yet (e.g. today's empty diary). */
  ensureOwner?: () => Promise<RichOwner>;
  /** Offered in the "/" menu: creates an AI note and returns its id (work items). */
  onAiNote?: () => Promise<number>;
  /** Fixed toolbar on top: text and background colour, styles, file button (e.g. the memo editor, window or full screen). */
  toolbar?: boolean;
  placeholder?: string;
  editable?: boolean;
  autoFocus?: boolean;
  /** Gets what the page can do to the live editor once it is ready (null when it goes away). */
  handle?: (h: RichHandle | null) => void;
};

/** What a page can do to an open editor. Used by: features/diary/Diary (본문에 붙이기). */
export type RichHandle = {
  /** Adds stored text (blocks JSON or markdown) at the end, as an edit that undo does not take back. */
  append: (more: string) => void;
};

// The AI note block shows the note itself (recording, minutes, transcript).
const AiNote = lazy(() => import("../features/work/AiNote").then((m) => ({ default: m.AiNoteById })));
const AiNoteBlock = createReactBlockSpec(
  { type: "aiNote", propSchema: { meetingId: { default: 0 } }, content: "none" },
  {
    render: ({ block }) => (
      <div className="rich-ai-note" contentEditable={false}>
        <Suspense fallback={<div className="ai-note ai-note-wait faint small">AI 노트 불러오는 중…</div>}>
          <AiNote id={Number(block.props.meetingId)} />
        </Suspense>
      </div>
    ),
  },
);
// The block types this editor knows: BlockNote's own plus "aiNote".
// The background first = outermost: bold inside a highlighted phrase must not cut its background in three.
const { backgroundColor, ...otherStyles } = defaultStyleSpecs;
const schema = BlockNoteSchema.create({ blockSpecs: { ...defaultBlockSpecs, aiNote: AiNoteBlock() }, styleSpecs: { backgroundColor, ...otherStyles } });

// Multi-tap keypads (Cheonjiin's ",.-/" key) reach "/" by replacing the
// character before it, i.e. text input over a range. BlockNote's "/" menu
// inserts at the cursor and ignores that range, so "-" stayed and "-/" came
// out. Runs before it: a range turned into "/" is replaced and the menu opened
// as for a typed "/"; a "/" turned into the next character closes the menu
// that "/" opened (it would stay open on the wrong character).
// The meta is the one BlockNote's own handler sets for a typed "/" (0.57), so
// picking an item deletes the "/" too; openSuggestionMenu would leave it.
// One transaction each: the text then matches what the keypad already shows.
const multiTapSlash = createExtension(({ editor }) => ({
  key: "multiTapSlash",
  runsBefore: ["suggestionMenu"],
  prosemirrorPlugins: [
    new Plugin({
      props: {
        handleTextInput(view, from, to, text, deflt) {
          if (from === to) return false;
          const menu = editor.getExtension(SuggestionMenu);
          const key = menu?.prosemirrorPlugins?.[0]?.spec.key;
          if (!menu || !key) return false;
          if (text === "/") {
            view.dispatch(deflt().setMeta(key, { triggerCharacter: "/" }).scrollIntoView());
            return true;
          }
          if (menu.shown() && view.state.doc.textBetween(from, to).includes("/")) {
            view.dispatch(deflt().setMeta(key, null));
            return true;
          }
          return false;
        },
      },
    }),
  ],
}));

// Text turned into a code block keeps its lines. A code block holds plain text
// only, and BlockNote drops everything else in the block: the line breaks made
// with Shift+Enter (two lines ran together as one word), and after a typed
// "```" the whole rest of a text with breaks or styles in it.
const codeKeepsLines = createExtension(({ editor }) => {
  const update = editor.updateBlock.bind(editor);
  editor.updateBlock = (target, to) => {
    const was = to.type === "codeBlock" && to.content === undefined ? editor.getBlock(target) : undefined;
    return update(target, was && was.type !== "codeBlock" && Array.isArray(was.content) ? { ...to, content: inlineText(was.content) } : to);
  };
  return {
    key: "codeKeepsLines",
    prosemirrorPlugins: [
      new Plugin({
        props: {
          handleTextInput(view, from, to, text) {
            const at = view.state.doc.resolve(from);
            // Only a text BlockNote's own "```" rule would lose part of.
            if (!/^\s$/.test(text) || at.parent.type.name !== "paragraph" || at.parent.childCount < 2) return false;
            const typed = at.parent.textBetween(0, at.parentOffset, "\n", "\n").match(/^```([\w+#.-]*)$/);
            if (!typed) return false;
            const rest = at.parent.textBetween(view.state.doc.resolve(to).parentOffset, at.parent.content.size, "\n", "\n");
            const block = editor.getTextCursorPosition().block;
            update(block, { type: "codeBlock", props: { language: typed[1] || "text" }, content: rest.replace(/^\n/, "") });
            editor.setTextCursorPosition(block, "start");
            return true;
          },
        },
      }),
    ],
  };
});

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
function restoreHeld(bs: RichBlock[]): unknown[] {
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
const editorBlocks = (v: string, opens?: (b: RichBlock) => boolean, taken?: Set<string>): RichBlock[] | null => {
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
const loads = (b: RichBlock) => {
  try {
    BlockNoteEditor.create({ schema, initialContent: [b] as never });
    return true;
  } catch {
    return false;
  }
};

type Blocks = ReturnType<typeof parseBlocks>;
type Doc = { type: string; content?: unknown; children?: unknown[] }[];
// A new editor always holds one empty paragraph: that counts as "no text" (stored as "").
const isEmptyDoc = (blocks: Doc) =>
  blocks.length === 0 || (blocks.length === 1 && blocks[0].type === "paragraph" && (!Array.isArray(blocks[0].content) || blocks[0].content.length === 0) && !(blocks[0].children?.length));

// Where a block (BlockNote's container node, by its id) starts in the document;
// its text starts 2 further in (container, then its content node).
function blockPos(doc: PmNode, id: string): number | null {
  let at: number | null = null;
  doc.descendants((node, pos) => {
    if (at !== null) return false;
    if (node.attrs?.id === id && node.type.name === "blockContainer") at = pos;
    return at === null;
  });
  return at;
}

// A stored text as a tree of blocks by id: each block's own JSON (without its
// children), its parent (null = top level) and the order of each block's
// children. null when it is not blocks that all have ids, each once (plain
// text or markdown from before the editor, blocks put together by code).
type Block = Record<string, unknown>;
type Tree = { own: Map<string, Block>; parent: Map<string, string | null>; kids: Map<string | null, string[]> };
function treeOf(v: string): Tree | null {
  const blocks = v.trim() ? (parseBlocks(v) as unknown as Block[] | null) : [];
  if (!blocks) return null;
  const t: Tree = { own: new Map(), parent: new Map(), kids: new Map([[null, []]]) };
  const walk = (list: unknown, p: string | null): boolean =>
    Array.isArray(list) &&
    list.every((b: Block) => {
      const id = b?.id;
      if (typeof id !== "string" || t.own.has(id)) return false;
      const { children, ...own } = b;
      t.own.set(id, own);
      t.parent.set(id, p);
      t.kids.get(p)!.push(id);
      t.kids.set(id, []);
      return walk(children ?? [], id);
    });
  return walk(blocks, null) ? t : null;
}

/**
 * Edits made here on top of a change from outside the editor has not taken in
 * yet (it waits while the user types), block by block at every depth: the
 * blocks changed, added, moved (or indented) or deleted here since `base`,
 * laid on `theirs`; every other block as in `theirs`, where it is there. A
 * block changed on both sides keeps this side's content; one deleted on one
 * side and changed on the other stays (its content as changed). `base` =
 * what the editor last took in or reported (as stored), `baseHere` = the same
 * as this editor writes it out (a block's JSON can differ in form, e.g.
 * default props, without being changed). null when one of them is not
 * blocks with ids (see treeOf).
 */
function mergeDocs(base: string, baseHere: string, theirs: string, mine: string): string | null {
  const B = treeOf(base), H = treeOf(baseHere), T = treeOf(theirs), M = treeOf(mine);
  if (!B || !H || !T || !M) return null;
  const json = (x: unknown) => JSON.stringify(x);
  const own = new Map(T.own);
  const parent = new Map(T.parent);
  const kids = new Map<string | null, string[]>([...T.kids].map(([k, v]) => [k, [...v]]));
  const prevIn = (t: Tree, id: string) => {
    const l = t.kids.get(t.parent.get(id) ?? null) ?? [];
    const i = l.indexOf(id);
    return i > 0 ? l[i - 1] : null;
  };
  // Whether block `p` (or its nearest block still here, as attach finds it)
  // is `id` or inside it, in the result so far.
  const under = (p: string | null, id: string) => {
    while (p !== null && !own.has(p)) p = M.parent.get(p) ?? null;
    for (const seen = new Set<string>(); p !== null && !seen.has(p); p = parent.get(p) ?? null) {
      if (p === id) return true;
      seen.add(p);
    }
    return false;
  };
  // Moved here: new, under another parent, or reordered among the blocks
  // that have this parent on both sides. Reordered = outside the longest run
  // of them kept in order, so moving one block (or one block leaving) marks
  // only that block, never its unmoved neighbours.
  const reordered = new Set<string>();
  for (const [p, hl] of H.kids) {
    const ml = M.kids.get(p);
    if (!ml) continue;
    const a0 = hl.filter((id) => M.own.has(id) && (M.parent.get(id) ?? null) === p);
    const b0 = ml.filter((id) => H.own.has(id) && (H.parent.get(id) ?? null) === p);
    // Only the stretch that differs goes in the table below (n x n cells: a
    // text of 3,000 lines would freeze typing). Both hold the same ids, so the
    // equal ends are in every longest run and the result is the same.
    let s = 0, e = 0;
    while (s < a0.length && a0[s] === b0[s]) s++;
    while (e < a0.length - s && a0[a0.length - 1 - e] === b0[b0.length - 1 - e]) e++;
    const a = a0.slice(s, a0.length - e), b = b0.slice(s, b0.length - e);
    // Longest common subsequence of a and b (table of suffix lengths).
    const L = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
    for (let i = a.length - 1; i >= 0; i--)
      for (let j = b.length - 1; j >= 0; j--) L[i][j] = a[i] === b[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1]);
    const kept = new Set<string>();
    for (let i = 0, j = 0; i < a.length && j < b.length; ) {
      if (a[i] === b[j]) {
        kept.add(a[i]);
        i++;
        j++;
      } else if (L[i + 1][j] >= L[i][j + 1]) i++;
      else j++;
    }
    for (const id of b) if (!kept.has(id)) reordered.add(id);
  }
  const detach = (id: string) => {
    const l = kids.get(parent.get(id) ?? null);
    const i = l ? l.indexOf(id) : -1;
    if (i >= 0) l!.splice(i, 1);
    return i;
  };
  // Under `p` (its nearest block still here, as it is here), after the
  // nearest block before it here that is under `p` too, else first.
  // When its parent is gone, where that parent was (the block before it
  // here, climbing out of gone parents too), not first in the list.
  const attach = (id: string, p0: string | null, prev: string | null) => {
    let p = p0;
    while (p !== null && !own.has(p)) p = M.parent.get(p) ?? null;
    const l = kids.get(p)!;
    const back = (x: string) => {
      const q = prevIn(M, x);
      if (q !== null) return q;
      const up = M.parent.get(x) ?? null;
      return up === p ? null : up;
    };
    let after = prev ?? (p0 !== p ? p0 : null);
    while (after !== null && !l.includes(after)) after = back(after);
    l.splice(after === null ? 0 : l.indexOf(after) + 1, 0, id);
    parent.set(id, p);
    if (!kids.has(id)) kids.set(id, []);
  };
  // Deleted here, unchanged there: gone; its children still there go where it was.
  for (const id of B.own.keys()) {
    if (M.own.has(id) || !own.has(id) || json(own.get(id)) !== json(B.own.get(id))) continue;
    const p = parent.get(id) ?? null;
    const at = detach(id);
    const rest = kids.get(id) ?? [];
    kids.get(p)!.splice(Math.max(at, 0), 0, ...rest);
    for (const c of rest) parent.set(c, p);
    own.delete(id);
    kids.delete(id);
  }
  // Changed, added or moved here, in document order (parents first).
  const visit = (list: string[]) => {
    for (const id of list) {
      const changed = json(H.own.get(id)) !== json(M.own.get(id));
      // Moved: see `reordered` (a block added just before it does not move it).
      const moved = !H.own.has(id) || (H.parent.get(id) ?? null) !== (M.parent.get(id) ?? null) || reordered.has(id);
      if (!own.has(id)) {
        // New here, or deleted there but changed here: (back) in.
        if (!H.own.has(id) || changed) {
          own.set(id, M.own.get(id)!);
          attach(id, M.parent.get(id) ?? null, prevIn(M, id));
        }
      } else {
        if (changed) own.set(id, M.own.get(id)!);
        // Not under one of its own blocks (moved there on the other side:
        // A under B here, B under A there): tried again at the end - a later
        // move here may take that block out of it first.
        if (moved && under(M.parent.get(id) ?? null, id)) waiting.push(id);
        else if (moved) {
          detach(id);
          attach(id, M.parent.get(id) ?? null, prevIn(M, id));
        }
      }
      visit(M.kids.get(id) ?? []);
    }
  };
  const waiting: string[] = [];
  visit(M.kids.get(null) ?? []);
  // Moves held back above, as long as one more becomes possible; the rest
  // stay where they are there.
  for (let more = true; more; ) {
    more = false;
    for (const id of [...waiting]) {
      if (under(M.parent.get(id) ?? null, id)) continue;
      detach(id);
      attach(id, M.parent.get(id) ?? null, prevIn(M, id));
      waiting.splice(waiting.indexOf(id), 1);
      more = true;
    }
  }
  // Every block once, reachable from the top: one left out of the tree
  // (any loop the rules above missed) goes at the end, never lost.
  const placed = new Set<string>();
  const build = (p: string | null): Block[] =>
    (kids.get(p) ?? []).filter((id) => own.has(id) && !placed.has(id) && placed.add(id)).map((id) => ({ ...own.get(id), children: build(id) }));
  const out = build(null);
  for (const id of own.keys()) {
    if (placed.has(id)) continue;
    placed.add(id);
    out.push({ ...own.get(id), children: build(id) });
  }
  return isEmptyDoc(out as unknown as Doc) ? "" : JSON.stringify(out);
}
// A place in the document, kept across a replace of it: the innermost block
// holding it (by id), the way down from it to the node holding the place
// (child indexes: [0] for a paragraph's text, [0, row, cell, 0] in a table,
// [0, row] for a selected cell), and where in that node: an offset in text,
// else which child it is before (a cell's index in its row, not a position
// that moves when an earlier cell's text changes length).
type Place = { id: string; path: number[]; off: number; child: boolean };
function placeOf(doc: PmNode, pos: number): Place | null {
  const r = doc.resolve(pos);
  for (let d = r.depth; d > 0; d--) {
    const n = r.node(d);
    if (n.type.name !== "blockContainer" || typeof n.attrs.id !== "string") continue;
    const path: number[] = [];
    for (let k = d; k < r.depth; k++) path.push(r.index(k));
    const child = !r.parent.inlineContent;
    return { id: n.attrs.id, path, off: child ? r.index(r.depth) : r.parentOffset, child };
  }
  return null;
}

// Back to a position: the same node in the same block, the offset clipped to
// its new length; null when that block or node is gone.
function posOf(doc: PmNode, p: Place): number | null {
  const start = blockPos(doc, p.id);
  if (start === null) return null;
  let node = doc.nodeAt(start);
  let at = start + 1;
  for (const i of p.path) {
    if (!node || i >= node.childCount) return null;
    for (let j = 0; j < i; j++) at += node.child(j).nodeSize;
    node = node.child(i);
    at += 1;
  }
  if (!node) return null;
  // A text offset only in a node that still holds text (the block may have
  // become an image or a table meanwhile, keeping its id).
  if (!p.child) return node.inlineContent ? at + Math.min(p.off, node.content.size) : null;
  if (node.inlineContent) return null;
  for (let j = 0; j < Math.min(p.off, node.childCount); j++) at += node.child(j).nodeSize;
  return at;
}

/** How a file shows its sync state; null when it syncs normally. */
function syncNote(a: Attachment): string | null {
  if (!a.sync) return a.local ? "동기화 안 함 · 이 기기에만" : "다른 기기에만 있음";
  if (!a.local && !a.on_drive) return "다른 기기에서 아직 올라오지 않음";
  return null;
}

/**
 * Files that don't sync get a small grey note on the block (selectors by attachment id).
 * Returns CSS text for a <style> tag: BlockNote draws the blocks itself, so
 * the note is added by CSS (::after) matched on each block's data-url.
 */
function syncStyles(files: Attachment[]) {
  const marked = files.map((a) => [a, syncNote(a)] as const).filter(([, n]) => n);
  if (!marked.length) return "";
  const sel = (a: Attachment) => `.rich .bn-block-content[data-url="${ATT_SCHEME}${a.id}"]`;
  return [
    `${marked.map(([a]) => sel(a)).join(",")}{position:relative;outline:1px dashed var(--line);outline-offset:2px;border-radius:6px}`,
    `${marked.map(([a]) => `${sel(a)}::after`).join(",")}{content:var(--att-note);position:absolute;top:4px;right:4px;font-size:11px;line-height:1.4;padding:1px 6px;border-radius:4px;background:var(--bg-soft);color:var(--text-soft);pointer-events:none}`,
    ...marked.map(([a, n]) => `${sel(a)}{--att-note:"${n}"}`),
  ].join("\n");
}

// Toolbar choices. Colours: [BlockNote's colour name (stored), label, CSS colour shown].
// Block types: [BlockNote type, label, props (heading level)].
const TEXT_COLORS: [string, string, string][] = [
  ["default", "기본", "var(--text)"], ["gray", "회색", "#9b9a97"], ["brown", "갈색", "#64473a"], ["red", "빨강", "#e03e3e"], ["orange", "주황", "#d9730d"],
  ["yellow", "노랑", "#dfab01"], ["green", "초록", "#4d6461"], ["blue", "파랑", "#0b6e99"], ["purple", "보라", "#6940a5"], ["pink", "분홍", "#ad1a72"],
];
const BG_COLORS: [string, string, string][] = [
  ["default", "없음", "transparent"], ["gray", "회색", "#ebeced"], ["brown", "갈색", "#e9e5e3"], ["red", "빨강", "#fbe4e4"], ["orange", "주황", "#f6e9d9"],
  ["yellow", "노랑", "#fbf3db"], ["green", "초록", "#ddedea"], ["blue", "파랑", "#ddebf1"], ["purple", "보라", "#eae4f2"], ["pink", "분홍", "#f4dfeb"],
];
// The CSS colour of the value at the cursor: a named colour from `list`, or a
// "#rrggbb" picked with "다른 색".
const shown = (list: [string, string, string][], v: string) => (isHex(v) ? v : list.find(([k]) => k === v)?.[2]);
/**
 * The .tb-bg ink class for a background swatch (styles.css): none (the
 * theme's text colour) with no background, so the "A" stays readable in dark
 * mode; dark ink on the light named backgrounds; for a custom "#rrggbb" the
 * ink that contrasts with its brightness.
 */
function bgInk(css: string | undefined) {
  if (!css || css === "transparent") return "";
  if (!/^#[0-9a-f]{6}$/i.test(css)) return "ink-dark";
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(css.slice(i, i + 2), 16));
  // Perceived brightness (ITU-R BT.601 weights), 0-255.
  return r * 0.299 + g * 0.587 + b * 0.114 > 140 ? "ink-dark" : "ink-light";
}

/**
 * BlockNote styles only its named colours; a "#rrggbb" one (from "다른 색")
 * needs a rule of its own. Watches the editor's text and returns the rules
 * for the hex colours in it.
 */
function useHexColorRules(root: React.RefObject<HTMLDivElement | null>) {
  const [hexes, setHexes] = useState("");
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    let frame = 0;
    const scan = () => {
      frame = 0;
      const found = new Set<string>();
      el.querySelectorAll("[data-value],[data-text-color],[data-background-color]").forEach((n) => {
        for (const a of ["data-value", "data-text-color", "data-background-color"]) {
          const v = n.getAttribute(a);
          if (isHex(v)) found.add(v.toLowerCase());
        }
      });
      const next = [...found].sort().join(",");
      setHexes((p) => (p === next ? p : next));
    };
    scan();
    const mo = new MutationObserver(() => (frame ||= requestAnimationFrame(scan)));
    mo.observe(el, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-value", "data-text-color", "data-background-color"] });
    return () => {
      mo.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [root]);
  // Only "#rrggbb" values reach here (isHex), so nothing can break out of the rule.
  return hexes
    .split(",")
    .filter(Boolean)
    .map((h) => `.rich [data-style-type=textColor][data-value="${h}"],.rich [data-text-color="${h}"]{color:${h}}.rich [data-style-type=backgroundColor][data-value="${h}"],.rich [data-background-color="${h}"]{background-color:${h}}`)
    .join("\n");
}

const BLOCK_TYPES: [string, string, Record<string, unknown>?][] = [
  ["paragraph", "본문"], ["heading", "제목 1", { level: 1 }], ["heading", "제목 2", { level: 2 }], ["heading", "제목 3", { level: 3 }],
  ["bulletListItem", "글머리 목록"], ["numberedListItem", "번호 목록"], ["checkListItem", "체크박스"], ["toggleListItem", "토글"], ["quote", "인용"], ["codeBlock", "코드"],
];

// Catches an editor that fails to open or to take a value in (blocks it
// cannot load), so only this text falls back, not the whole page.
class EditorGuard extends Component<{ onError: () => void; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  componentDidCatch(e: unknown) {
    console.error("editor failed to open", e);
    this.props.onError();
  }
  render() {
    return this.state.failed ? null : this.props.children;
  }
}

/**
 * Notion-style editor (BlockNote): "# " heading 1, "## " heading 2, "- " list,
 * "[] " checkbox, "> " toggle, '" ' quote, "```" code, "/" for every block, and
 * files or images dropped/pasted right where they go in the text. Stores the
 * blocks as JSON; older plain text / markdown is read as markdown. A value it
 * fails to open is opened again with only the blocks that fail to load turned
 * into code blocks holding their stored JSON (every other block as it is, so
 * an edit loses nothing); if it fails even so, or is not blocks, it is shown
 * read-only (nothing typed, nothing written over it).
 * Used by: components/RichText (lazy-loaded).
 */
export default function RichEditor(props: Props) {
  // blocks: the value is blocks, so the editor can be opened with the ones
  // that fail to load held as code blocks (EditorBody `fit`).
  const [failed, setFailed] = useState<{ value: unknown; blocks: boolean; times: number; n: number } | null>(null);
  const same = failed !== null && props.value === failed.value;
  if (same && (failed.times > 1 || !failed.blocks)) {
    return (
      <div className="muted" style={{ whiteSpace: "pre-wrap" }}>
        이 글을 편집기로 열지 못해 읽기 전용으로 보여 줍니다.{"\n\n"}{richPlain(props.value) || (typeof props.value === "string" ? props.value : "")}
      </div>
    );
  }
  const fail = () => {
    const v = props.value;
    const blocks = typeof v === "string" && editorBlocks(v) !== null;
    // n: a fresh editor after every failure (and only then: an edit in the
    // reopened one changes the value without remounting it).
    setFailed((f) => ({ value: v, blocks, times: f && f.value === v ? f.times + 1 : 1, n: (f?.n ?? 0) + 1 }));
  };
  // Always the value itself (never a stand-in for it: one coming back after
  // an edit or an undo would look like a change from outside); only how the
  // reopened editor first fills itself differs.
  return (
    <EditorGuard key={failed?.n ?? 0} onError={fail}>
      <EditorBody {...props} fit={failed !== null} />
    </EditorGuard>
  );
}

function EditorBody({ value: given, onChange, owner, ensureOwner, onAiNote, toolbar, placeholder, editable = true, autoFocus, handle, fit }: Props & { fit?: boolean }) {
  // Stored values come from any app version: anything but text opens as empty
  // instead of crashing the page (a diary field once held `false` here).
  const value = typeof given === "string" ? given : "";
  const dark = useDarkTheme();
  const root = useRef<HTMLDivElement>(null);
  const hexRules = useHexColorRules(root);
  // Refs mirror the newest props/state for callbacks that the editor keeps
  // from its first render (uploadFile, resolveFileUrl) and would otherwise see stale values.
  const ownerRef = useRef(owner);
  ownerRef.current = owner;
  const ensureRef = useRef(ensureOwner);
  ensureRef.current = ensureOwner;
  const [files, setFiles] = useState<Attachment[]>([]);
  const filesRef = useRef(files);
  filesRef.current = files;
  // The Drive sync size limit (MB); bigger files stay on this device.
  const limit = useRef(10);

  // The record's files: where each one is on this device, and whether it syncs.
  const ownerKey = owner ? `${owner.table}:${owner.id}` : "";
  // The list request under way: resolveFileUrl waits for it, or a text with 30
  // pictures would ask for the same list 31 times while it is drawn.
  const listing = useRef<{ key: string; answer: Promise<Attachment[]> } | null>(null);
  const list = (o: RichOwner) => {
    const mine = { key: `${o.table}:${o.id}`, answer: api.attList(o.table, o.id) };
    listing.current = mine;
    const done = () => {
      if (listing.current === mine) listing.current = null;
    };
    mine.answer.then(done, done);
    return mine.answer;
  };
  useEffect(() => {
    if (!owner) return setFiles([]);
    // Only the newest answer counts, and none that comes after the record changed.
    let newest = 0;
    const load = () => {
      const mine = ++newest;
      list(owner).then((l) => mine === newest && setFiles(l)).catch(() => {});
    };
    load();
    api.attSummary().then((s) => (limit.current = s.limit_mb)).catch(() => {});
    const off = onDbChange((t) => (t === "attachments" || t === "*") && load());
    return () => {
      newest = -1;
      off();
    };
  }, [ownerKey]); // eslint-disable-line react-hooks/exhaustive-deps
  // A file that reached this device after its block was drawn: BlockNote asks
  // for the address once and got "" then, so it is put in here. Not an edit
  // (only the drawn element changes), and an address already there stays: a
  // player would start over. No src at all = BlockNote's own answer is coming.
  useEffect(() => {
    for (const f of files) {
      if (!f.local || !f.path) continue;
      const src = convertFileSrc(f.path);
      root.current
        ?.querySelectorAll(`[data-url="${ATT_SCHEME}${f.id}"] :is(.bn-visual-media, .bn-audio)`)
        .forEach((el) => el.getAttribute("src") === "" && el.setAttribute("src", src));
    }
  }, [files]);

  // Uploads one file as an attachment of the owner (creating the owner first
  // if needed). Errors are shown and re-thrown, so BlockNote drops the block.
  const upload = async (file: File) => {
    let o = ownerRef.current;
    const ensure = ensureRef.current;
    // The record could not be read or made: the file is not in the text.
    if (!o && ensure) o = await userWrite(`file:${file.name}:${file.size}`, ensure).catch((e) => {
      toast(String(e), "error");
      throw e;
    });
    if (!o) {
      const msg = "저장한 뒤에 파일을 넣을 수 있습니다";
      toast(msg, "error");
      throw new Error(msg);
    }
    try {
      const row = await api.attUpload(o.table, o.id, file);
      if (file.size > limit.current * 1024 * 1024) {
        toast(`'${file.name}'(${fmtSize(file.size)})은 동기화 기준 ${limit.current}MB를 넘어 이 기기에만 보관됩니다. 파일을 우클릭하거나 길게 누르면 바꿀 수 있습니다.`);
      }
      return row as unknown as Attachment;
    } catch (e) {
      toast(String(e), "error");
      throw e;
    }
  };

  // The content at first open only (empty deps): later values arrive through
  // the "change from outside" effect below.
  // Reopened after a failure (`fit`): each top-level block that fails to load
  // goes in as a code block holding it (see fitBlocks).
  const initial = useMemo(() => editorBlocks(value, fit ? loads : undefined), []); // eslint-disable-line react-hooks/exhaustive-deps
  // The line being typed scrolls clear of a bar stuck to the bottom (.save-bar,
  // about 57px) and of the phone's navigation bar under it. One line more than
  // the bar, as an empty line is measured by its top edge. The threshold starts
  // the scroll and the margin is where it stops, so a smaller margin would
  // scroll the wrong way.
  const scrollRoom = useMemo(() => {
    const bottom = 96 + safeInsets().bottom;
    return {
      scrollThreshold: { top: 0, left: 0, right: 0, bottom },
      scrollMargin: { top: 72, left: 0, right: 0, bottom },
    };
  }, []);
  // Created once per mounted editor; the options are read only at creation.
  const editor = useCreateBlockNote({
    schema,
    extensions: [multiTapSlash(), codeKeepsLines(), pastedSpaces()],
    _tiptapOptions: { editorProps: scrollRoom },
    // A click on a link is left to tauri-plugin-opener, whose page script opens
    // <a target="_blank"> in the browser. BlockNote would call window.open as
    // well: the link would open twice.
    links: { onClick: () => true },
    // HTML that is not markdown text keeps its own structure: whether the
    // text beside it is markdown was decided here.
    pasteHandler: ({ event, editor: e, defaultPasteHandler }) => pasteMarkdown(e, event.clipboardData) || defaultPasteHandler({ prioritizeMarkdownOverHTML: false }),
    initialContent: initial && initial.length ? (initial as never) : undefined,
    dictionary: { ...ko, placeholders: { ...ko.placeholders, default: placeholder ?? ko.placeholders.default } },
    // A file put into the text is uploaded as an attachment of the record;
    // the text keeps only its id.
    uploadFile: async (file: File) => `${ATT_SCHEME}${(await upload(file)).id}`,
    // Each device shows its own copy of the file (or nothing if it isn't here).
    resolveFileUrl: async (url: string) => {
      if (!url.startsWith(ATT_SCHEME)) return url;
      const id = Number(url.slice(ATT_SCHEME.length));
      const find = (l: Attachment[]) => l.find((f) => f.id === id);
      const o = ownerRef.current;
      let a = find(filesRef.current);
      const running = listing.current;
      if (!a && o && running?.key === `${o.table}:${o.id}`) a = find(await running.answer.catch(() => []));
      // A file added after that request was sent is not in its answer.
      if (!a && o) a = find(await list(o).catch(() => []));
      // It may have arrived while this waited.
      if (!a?.local) a = find(filesRef.current) ?? a;
      return a?.local && a.path ? convertFileSrc(a.path) : "";
    },
  });

  // Puts a file at the cursor: into the line itself when that line is empty.
  const placeFile = (a: { id: number; name: string; mime: string | null }) => {
    const block = fileBlock(a) as never;
    const cur = editor.getTextCursorPosition().block as unknown as { type: string; content?: unknown[] };
    if (cur.type === "paragraph" && Array.isArray(cur.content) && cur.content.length === 0) editor.updateBlock(cur as never, block);
    else editor.insertBlocks([block], cur as never, "after");
  };
  // Let LooseFiles' "본문에 넣기" reach this editor (see lib/rich registerInserter).
  useEffect(() => (owner ? registerInserter(owner.table, owner.id, placeFile) : undefined), [ownerKey]); // eslint-disable-line react-hooks/exhaustive-deps

  // Content put in by code (conversion, a change from outside) is not an edit:
  // it must not be saved back, or opening a note would rewrite it.
  // `quiet` > 0 while such content goes in; it drops again in a microtask,
  // i.e. after the change notification this replacement causes.
  // Not an undo step either: undo would take synced text out again and the
  // next save would store the older text. (Undo steps from before it no
  // longer apply to the replaced document, so undo starts over from here.)
  const quiet = useRef(0);
  const replace = (blocks: unknown) => {
    quiet.current++;
    try {
      const doc = editor.document;
      editor.transact((tr) => {
        tr.setMeta("addToHistory", false);
        editor.replaceBlocks(doc, blocks as never);
      });
      baseHere.current = docText();
    } finally {
      queueMicrotask(() => quiet.current--);
    }
  };

  // Plain text / markdown from before the editor: shown converted; stored as
  // blocks only once the user edits it.
  // `lastEmitted`: the value this editor last reported (or received), so its
  // own change coming back as `value` is not mistaken for an outside change.
  const lastEmitted = useRef(value);
  // The same content as this editor writes it out (see mergeDocs); null
  // until the editor has it.
  const baseHere = useRef<string | null>(null);
  const docText = () => {
    const doc = editor.document as unknown as Doc;
    return isEmptyDoc(doc) ? "" : JSON.stringify(restoreHeld(doc as unknown as RichBlock[]));
  };
  useEffect(() => {
    if (!initial && value.trim()) {
      replace(readMarkdown(editor, value));
    }
    baseHere.current = docText();
    if (autoFocus) editor.focus();
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  // A change from outside (sync, another screen) while this one isn't being edited.
  const valueRef = useRef(value);
  valueRef.current = value;
  // The newest content: the value, or what was last reported in its place
  // while the page has not re-rendered with it yet (two changes in one event,
  // a timer before the render). Merging onto the older value then would drop
  // the edits that report carried.
  const sent = useRef<{ out: string; over: string } | null>(null);
  const incoming = () => {
    if (sent.current && valueRef.current !== sent.current.over) sent.current = null;
    return sent.current ? sent.current.out : valueRef.current;
  };
  const toBlocks = (v: string) => {
    const blocks: Blocks = editorBlocks(v);
    return blocks ?? (v.trim() ? readMarkdown(editor, v) : []);
  };
  // Puts the value `v` in place of the document. A block in it the editor
  // fails to load (a newer app's) makes replaceBlocks throw with the document
  // left as it was; then it goes in again with each top-level block that
  // fails held as a code block (fitBlocks: written back as it was). Throws
  // only if even that fails - before any caller has recorded `v` as taken in
  // (else the next keystroke would report the old text over it).
  const put = (v: string) => {
    try {
      replace(toBlocks(v));
    } catch (e) {
      const safe = editorBlocks(v, loads);
      if (!safe) throw e;
      replace(safe);
    }
  };
  // Held back only while the user is typing here (replacing the document
  // would move the cursor under their hands); otherwise taken even with the
  // focus in the editor - a window left in the background keeps it there,
  // and the next keystroke would report the old text over the new.
  const typedAt = useRef(0);
  const retry = useRef<number | undefined>(undefined);
  // The focus is in the editor's own UI (the toolbar's block type list, the
  // "다른 색" dialog opened over it): replacing the document then would drop
  // the selection the formatting is being chosen for.
  // The dialog says so itself: clicking its title or padding leaves the focus
  // on the page, not in it.
  const dialogOpen = useRef(false);
  // The outside value a held composition was last ended for.
  const ended = useRef<string | null>(null);
  const inOwnUi = () => {
    if (dialogOpen.current) return true;
    const a = document.activeElement;
    const dialog = a?.closest(".modal-back");
    return !!a && (!!root.current?.contains(a) || (!!dialog && !dialog.contains(root.current)));
  };
  const takeOutside = () => {
    if (incoming() === lastEmitted.current) return;
    const later = (ms: number) => {
      window.clearTimeout(retry.current);
      retry.current = window.setTimeout(() => alive.current && takeOutside(), ms);
    };
    const view = editor.prosemirrorView;
    const focused = editor.isFocused();
    if (dialogOpen.current) return later(1000);
    if (focused) {
      const wait = typedAt.current + 1500 - Date.now();
      // A syllable still being composed (Korean IME) changes nothing until
      // it is done: replacing under it would garble it. Each composed key is
      // a change (typedAt), so one held without typing is the user pausing:
      // a desktop IME keeps it open until the next key, which would then
      // report the old text over the new - so it is ended (blurring makes the
      // browser commit it; the syllable stays) and the focus put back. On
      // Android the editor ends it by itself after 5 s.
      if (view?.composing) {
        // One that cannot be merged (see report) does not wait at all: the
        // composition ends now, so only the syllable or word in it can be
        // lost, not everything typed while it waited.
        const now = !mergeable();
        // Once per value: a browser where blurring does not end it just waits.
        if ((!now && (wait > 0 || /Android/i.test(navigator.userAgent))) || ended.current === incoming()) return later(300);
        ended.current = incoming();
        view.dom.blur();
        editor.focus();
        return later(50);
      }
      // One that cannot be merged with typing (see mergeDocs) is not held.
      if (wait > 0 && mergeable()) return later(wait);
    } else if (inOwnUi()) return later(1000);
    takeNow(incoming());
  };
  // Whether report could lay edits made now on top of the outside value
  // (mergeDocs): both it and what the editor last took in are blocks with ids.
  const mergeable = () => treeOf(incoming()) !== null && treeOf(lastEmitted.current) !== null;
  // Puts `v` in the editor now, the cursor or selection kept where it was.
  const takeNow = (v: string) => {
    const view = editor.prosemirrorView;
    const focused = editor.isFocused();
    // The cursor (or selection) to put back after: each end as an offset in
    // its own block (a selection may span several).
    const at = focused ? editor.getTextCursorPosition().block.id : null;
    // As the selection describes itself (a cell selection by its cells, not
    // by the text range inside the first one).
    const sel = focused && view ? (view.state.selection.toJSON() as { anchor?: number; head?: number }) : null;
    const anchor = sel && view && sel.anchor !== undefined ? placeOf(view.state.doc, sel.anchor) : null;
    const head = sel && view && sel.anchor !== undefined ? placeOf(view.state.doc, sel.head ?? sel.anchor) : null;
    put(v);
    lastEmitted.current = v;
    if (!at || !view) return;
    // Same places when their blocks are still there (clipped to the new
    // length); else the end of the cursor's block when it holds text.
    try {
      const doc = view.state.doc;
      const a = anchor && posOf(doc, anchor);
      const h = head && posOf(doc, head);
      // Everything selected (no places): everything again. Another kind
      // without places (the gap cursor beside an image: one old position,
      // meaningless in the new document) falls back below.
      if (sel && (sel as { type?: string }).type === "all") return view.dispatch(view.state.tr.setSelection(Selection.fromJSON(doc, sel)));
      if (a === null || a === undefined || h === null || h === undefined || !sel) throw new Error("gone");
      // The same kind of selection (text, table cells, a whole block) at the same places.
      view.dispatch(view.state.tr.setSelection(Selection.fromJSON(doc, { ...sel, anchor: a, head: h })));
    } catch {
      try {
        if (editor.getBlock(at)) editor.setTextCursorPosition(at, "end");
      } catch {
        /* not a text block: the cursor stays where the replace left it */
      }
    }
  };
  useEffect(takeOutside, [value, editor]); // eslint-disable-line react-hooks/exhaustive-deps
  // One skipped while focused goes in when the focus leaves the editor (after
  // the browser has moved it: a click in the toolbar keeps it inside).
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => void (alive.current = false);
  }, []);
  const onBlur = () => window.setTimeout(() => alive.current && takeOutside(), 0);

  // BlockNote's change callback: report the new content, unless it was put in by code.
  const emit = () => {
    if (quiet.current > 0) return;
    typedAt.current = Date.now();
    report();
  };
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const report = () => {
    const next = docText();
    if (next === lastEmitted.current) return;
    // A change from outside still held back (typing, a syllable being
    // composed, the colour dialog): the edits go on top of it, or this text
    // would overwrite it. The editor shows the result once it takes it in
    // (the value then differs from what it holds).
    const theirs = incoming();
    const merged = theirs !== lastEmitted.current ? mergeDocs(lastEmitted.current, baseHere.current ?? lastEmitted.current, theirs, next) : next;
    if (merged === null) {
      // It cannot be merged (markdown, blocks put together by code: an AI
      // summary, text appended elsewhere): it goes in as it is rather than
      // be overwritten - only this last change is lost (each one is
      // reported at once, and such a value is not held while typing; see
      // mergeable). Not under a syllable being composed: takeOutside ends it
      // at once and then takes the value.
      if (editor.prosemirrorView?.composing) {
        window.setTimeout(() => alive.current && takeOutside(), 0);
        return;
      }
      sent.current = null;
      takeNow(theirs);
      return;
    }
    const out = merged;
    lastEmitted.current = next;
    baseHere.current = next;
    sent.current = { out, over: valueRef.current };
    onChangeRef.current(out);
  };

  // `handle`: lets the page add text at the end of the live document (a
  // diary's 본문에 붙이기). It goes in as an edit, reported at once (even while
  // other content is going in quietly), but not as an undo step: undoing it
  // would save the text without it after its source was dropped. Only the new
  // blocks go in, so what was typed before can still be undone, and a file
  // still being inserted is not disturbed.
  useEffect(() => {
    if (!handle) return;
    handle({
      append: (more: string) => {
        // As a value opens (see editorBlocks): a block the editor cannot load
        // goes in as a code block holding it, never throws away the text
        // (the diary has already moved it out of its field when this runs).
        if (!more.trim()) return;
        // A change from outside skipped while focused (synced text) goes in
        // first, or the text reported below would overwrite it. Not as an
        // undo step either: undo would then take it out again.
        if (incoming() !== lastEmitted.current) {
          const v = incoming();
          put(v);
          lastEmitted.current = v;
        }
        // Ids already in the document get new ones (the same template text
        // added to a diary day twice).
        const taken = blockIds(editor.document as unknown[]);
        const blocks = editorBlocks(more, loads, taken) ?? readMarkdown(editor, more);
        if (!blocks.length) return;
        const doc = editor.document;
        editor.transact((tr) => {
          tr.setMeta("addToHistory", false);
          if (isEmptyDoc(doc as unknown as Doc)) editor.replaceBlocks(doc, blocks as never);
          else editor.insertBlocks([{ type: "paragraph", content: [] }, ...blocks] as never, doc[doc.length - 1], "after");
        });
        report();
      },
    });
    return () => handle(null);
  }, [editor]); // eslint-disable-line react-hooks/exhaustive-deps

  // Notion's shortcuts that differ from BlockNote's: "> " makes a toggle (not
  // a quote) and '" ' makes a quote. Handled before the space is typed, so
  // BlockNote's own "> " rule never runs.
  const onKeyDownCapture = (e: React.KeyboardEvent) => {
    if (e.key !== " " || e.nativeEvent.isComposing) return;
    const block = editor.getTextCursorPosition().block as unknown as { type: string; content?: { type: string; text?: string }[] };
    if (block.type !== "paragraph" || !Array.isArray(block.content)) return;
    // Non-text pieces become \u0000 so they can never match ">" or '"'.
    const text = block.content.map((c) => (c.type === "text" ? c.text ?? "" : "\u0000")).join("");
    const to = text === ">" ? "toggleListItem" : text === '"' ? "quote" : null;
    if (!to) return;
    e.preventDefault();
    e.stopPropagation();
    editor.updateBlock(block as never, { type: to, content: [] } as never);
  };

  // A file in the text: a click saves and opens it; right click or long press
  // opens its settings (name, sync, delete), like the file cards.
  const [fileMenu, setFileMenu] = useState<number | null>(null);
  const pressTimer = useRef<number | undefined>(undefined);
  const pressed = useRef(false);
  // The attachment id of the file block under the event target, or null.
  const fileAt = (t: EventTarget | null) => {
    const el = (t as HTMLElement | null)?.closest?.(`[data-url^="${ATT_SCHEME}"]`);
    return el ? Number(el.getAttribute("data-url")!.slice(ATT_SCHEME.length)) : null;
  };
  const fileHandlers = {
    // Only files shown as a name: a click on a picture or player selects,
    // resizes or plays it. With Shift the click extends the text selection.
    onClick: (e: React.MouseEvent) => {
      if (e.shiftKey || !(e.target as HTMLElement).closest(".bn-file-name-with-icon")) return;
      const a = files.find((f) => f.id === fileAt(e.target));
      if (a) saveAndOpen(a);
    },
    onContextMenu: (e: React.MouseEvent) => {
      const id = fileAt(e.target);
      if (id == null) return;
      e.preventDefault();
      setFileMenu(id);
    },
    onTouchStart: (e: React.TouchEvent) => {
      pressed.current = false;
      const id = fileAt(e.target);
      if (id == null) return;
      pressTimer.current = window.setTimeout(() => {
        pressed.current = true;
        navigator.vibrate?.(20);
        setFileMenu(id);
      }, 550);
    },
    onTouchEnd: (e: React.TouchEvent) => {
      window.clearTimeout(pressTimer.current);
      if (pressed.current) e.preventDefault(); // A long press is not also a click.
    },
    onTouchMove: () => window.clearTimeout(pressTimer.current),
  };
  const menuFile = files.find((f) => f.id === fileMenu);

  // The "/" menu: BlockNote's default entries, plus "AI 노트" when the page
  // offers one (work items), filtered by what was typed after "/".
  const slashItems = async (query: string) => {
    const items = getDefaultReactSlashMenuItems(editor);
    if (onAiNote) {
      items.push({
        title: "AI 노트",
        subtext: "회의 녹음 · 받아쓰기 · 요약을 이 자리에",
        aliases: ["ai", "녹음", "회의", "회의록", "노트", "note"],
        group: "업무",
        icon: <Icon svg={micIcon} size={18} />,
        onItemClick: () => {
          onAiNote()
            .then((id) => insertOrUpdateBlockForSlashMenu(editor, { type: "aiNote", props: { meetingId: id } } as never))
            .catch((e) => toast(String(e), "error"));
        },
      });
    }
    return filterSuggestionItems(items, query);
  };

  return (
    <div ref={root} className={`rich ${toolbar ? "rich-full" : ""}`} onKeyDownCapture={editable ? onKeyDownCapture : undefined} onBlur={onBlur} {...fileHandlers}>
      {/* Per-file sync notes (see syncStyles) and the colours picked with "다른 색". */}
      <style>{`${syncStyles(files)}\n${hexRules}`}</style>
      {toolbar && editable && <Toolbar editor={editor} upload={upload} place={placeFile} dialogOpen={dialogOpen} />}
      <BlockNoteView editor={editor} editable={editable} theme={dark ? "dark" : "light"} onChange={emit} slashMenu={false} formattingToolbar={false}>
        <SuggestionMenuController triggerCharacter="/" getItems={slashItems} />
        {/* The floating toolbar, unless there is the fixed one. */}
        {!toolbar && editable && <FormattingToolbarController formattingToolbar={FloatingToolbar} />}
      </BlockNoteView>
      {menuFile && <AttachmentEditor a={menuFile} limitMb={limit.current} onClose={() => setFileMenu(null)} />}
    </div>
  );
}

// BlockNote's floating toolbar without its download button: it calls
// window.open with the file's own address, which opens nothing. A file is saved
// by a click on its name or from its settings (right click, long press).
const FloatingToolbar = (p: FormattingToolbarProps) => (
  <FormattingToolbar {...p}>{getFormattingToolbarItems(p.blockTypeSelectItems).filter((i) => i.key !== "fileDownloadButton")}</FormattingToolbar>
);

type Ed = BlockNoteEditor<any, any, any>; // eslint-disable-line @typescript-eslint/no-explicit-any

/** The full-screen editor's fixed toolbar. Buttons keep the text's selection (mousedown is not let through). */
function Toolbar({ editor, upload, place, dialogOpen }: { editor: Ed; upload: (f: File) => Promise<Attachment>; place: (a: Attachment) => void; dialogOpen: React.MutableRefObject<boolean> }) {
  // The editor is not React state, so re-render by hand (bump a counter) when
  // its selection or content changes; the buttons then show the current styles.
  const [, force] = useState(0);
  // Which colour pop-up is open (text / background), and the file being uploaded.
  const [pop, setPop] = useState<"text" | "bg" | null>(null);
  useEscLayer(!!pop, () => setPop(null));
  // On a phone it lies over the page (styles.css: fixed), since the toolbar cuts off what leaves it:
  // under the toolbar, but always whole above the menu bar, and it goes along when the page scrolls.
  const popBox = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const place = () => {
      const el = popBox.current;
      const bar = el?.closest(".rich-toolbar")?.getBoundingClientRect();
      if (!el || !bar) return;
      el.style.top = "";
      if (getComputedStyle(el).position !== "fixed") return;
      const ins = safeInsets();
      const menu = document.querySelector(".tab-bar")?.getBoundingClientRect();
      const floor = menu?.height ? menu.top : window.innerHeight - ins.bottom;
      const top = Math.max(ins.top + 8, Math.min(bar.bottom + 4, floor - el.offsetHeight - 8));
      el.style.top = `${top}px`;
    };
    place();
    if (!pop) return;
    window.addEventListener("scroll", place, true);
    window.addEventListener("resize", place);
    return () => {
      window.removeEventListener("scroll", place, true);
      window.removeEventListener("resize", place);
    };
  }, [pop]);
  // "다른 색" open for the text or background colour.
  const [custom, setCustom] = useState<"textColor" | "backgroundColor" | null>(null);
  // Told to the editor: changes from outside wait while it is open (see inOwnUi).
  useEffect(() => {
    dialogOpen.current = !!custom;
    return () => void (dialogOpen.current = false);
  }, [custom, dialogOpen]);
  const [palette] = usePalette();
  const [busy, setBusy] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const a = editor.onSelectionChange(() => force((x) => x + 1));
    const b = editor.onChange(() => force((x) => x + 1));
    return () => {
      a();
      b();
    };
  }, [editor]);
  const styles = editor.getActiveStyles() as Record<string, unknown>;
  const block = editor.getTextCursorPosition().block as unknown as { type: string; props?: { level?: number } };
  // The BLOCK_TYPES entry of the block at the cursor (-1 = another kind, shown as "—").
  const typeIndex = BLOCK_TYPES.findIndex(([t, , p]) => t === block.type && (!p || p.level === block.props?.level));
  const keep = (e: React.MouseEvent) => e.preventDefault();
  const toggle = (s: string) => {
    editor.toggleStyles({ [s]: true } as never);
    editor.focus();
  };
  const color = (kind: "textColor" | "backgroundColor", c: string) => {
    if (c === "default") editor.removeStyles({ [kind]: "" } as never);
    else editor.addStyles({ [kind]: c } as never);
    setPop(null);
    editor.focus();
  };
  const addFiles = async (list: FileList | null) => {
    if (!list?.length) return;
    for (const f of Array.from(list)) {
      setBusy(f.name);
      try {
        place(await upload(f));
      } catch {
        /* told by upload */
      }
    }
    setBusy(null);
    if (input.current) input.current.value = "";
    editor.focus();
  };
  // The colour name active at the cursor.
  const cur = (kind: "textColor" | "backgroundColor") => (styles[kind] as string) || "default";
  return (
    <>
    <div className="rich-toolbar" onMouseDown={keep}>
      <select
        value={typeIndex < 0 ? "" : String(typeIndex)}
        onChange={(e) => {
          const [type, , props] = BLOCK_TYPES[Number(e.target.value)];
          editor.updateBlock(block as never, { type, props } as never);
          editor.focus();
        }}
        onMouseDown={(e) => e.stopPropagation()}
        aria-label="블록 종류"
      >
        {typeIndex < 0 && <option value="">—</option>}
        {BLOCK_TYPES.map(([, label], i) => <option key={i} value={i}>{label}</option>)}
      </select>
      <span className="rich-toolbar-sep" />
      {([["bold", boldIcon, "굵게 (Ctrl+B)"], ["italic", italicIcon, "기울임 (Ctrl+I)"], ["underline", underlineIcon, "밑줄 (Ctrl+U)"], ["strike", strikeIcon, "취소선"], ["code", codeIcon, "코드"]] as const).map(([s, svg, t]) => (
        <button key={s} className={`tb-btn tb-${s} ${styles[s] ? "on" : ""}`} title={t} aria-label={t} aria-pressed={!!styles[s]} onClick={() => toggle(s)}><Icon svg={svg} size={20} /></button>
      ))}
      <span className="rich-toolbar-sep" />
      <span className="tb-pop-wrap">
        <button className="tb-btn" title="글자 색" onClick={() => setPop(pop === "text" ? null : "text")}>
          <span style={{ color: shown(TEXT_COLORS, cur("textColor")), fontWeight: 700 }}>A</span>
          <span className="tb-under" style={{ background: shown(TEXT_COLORS, cur("textColor")) }} />
        </button>
        <button className="tb-btn" title="배경 색" onClick={() => setPop(pop === "bg" ? null : "bg")}>
          <span className={`tb-bg ${bgInk(shown(BG_COLORS, cur("backgroundColor")))}`} style={{ background: shown(BG_COLORS, cur("backgroundColor")) }}>A</span>
        </button>
        {pop && (
          <span className="tb-pop" ref={popBox}>
            <span className="faint small">{pop === "text" ? "글자 색" : "배경 색"}</span>
            <span className="tb-swatches">
              {(pop === "text" ? TEXT_COLORS : BG_COLORS).map(([k, label, css]) => (
                <button key={k} className={`tb-swatch ${cur(pop === "text" ? "textColor" : "backgroundColor") === k ? "on" : ""}`} title={label} onClick={() => color(pop === "text" ? "textColor" : "backgroundColor", k)}>
                  {pop === "text" ? <span style={{ color: css, fontWeight: 700 }}>A</span> : <span className={`tb-bg ${bgInk(css)}`} style={{ background: css }}>A</span>}
                </button>
              ))}
            </span>
            <button className="btn sm" onClick={() => { setCustom(pop === "text" ? "textColor" : "backgroundColor"); setPop(null); }}>
              <span className="color-more-dot" />다른 색…
            </button>
            {pop === "bg" && <RadiusSlider />}
          </span>
        )}
      </span>
      <span className="rich-toolbar-sep" />
      {/* The button keeps its text while a file goes in (its name is in the tooltip and read out): a longer one would push the toolbar. */}
      <span className="sr-only" role="status">{busy ? `올리는 중: ${busy}` : ""}</span>
      <button className="tb-btn wide" title={busy ? `올리는 중: ${busy}` : "파일 첨부 (커서 위치에 들어갑니다)"} onClick={() => input.current?.click()} disabled={!!busy}>
        <Icon svg={attachIcon} size={18} /> 파일
      </button>
      <input ref={input} type="file" multiple hidden onChange={(e) => addFiles(e.target.files)} />
    </div>
    {/* Outside the toolbar: its mousedown guard would keep the dialog's boxes from taking focus. */}
    {custom && (
      <ColorDialog
        title={custom === "textColor" ? "글자 색" : "배경 색"}
        value={isHex(cur(custom)) ? cur(custom) : null}
        palette={palette}
        onApply={(hex) => color(custom, hex)}
        onClose={() => setCustom(null)}
      />
    )}
    </>
  );
}
