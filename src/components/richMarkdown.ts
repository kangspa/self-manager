import { createExtension } from "@blocknote/core";
import type { BlockNoteEditor } from "@blocknote/core";
import { Fragment, type Node as PmNode, Slice } from "prosemirror-model";
import { Plugin } from "prosemirror-state";
import { hasInline, inlineSource, isMarkdown, keepSpaces, markSpaces, type MdBlock, readMarkdownTree, splitPictures, withoutStart } from "../lib/markdown";
import type { RichBlock } from "../lib/rich";

// Markdown in the rich-text editor: reading it into blocks and pasting it.
// The structure is read by lib/markdown; BlockNote reads the words.
// Used by: components/RichEditor.

// Any editor, whatever blocks its schema has.
type Ed = BlockNoteEditor<any, any, any>; // eslint-disable-line @typescript-eslint/no-explicit-any

// Pasted markdown goes in as HTML, with the spaces HTML would drop marked
// (lib/markdown markSpaces); this turns the marks back into spaces on the way in.
export const pastedSpaces = createExtension(() => ({
  key: "pastedSpaces",
  prosemirrorPlugins: [
    new Plugin({
      props: {
        transformPasted: (slice) => {
          const fix = (f: Fragment): Fragment => {
            const out: PmNode[] = [];
            f.forEach((n) => out.push(n.isText ? n.type.schema.text(keepSpaces(n.text ?? ""), n.marks) : n.copy(fix(n.content))));
            return Fragment.fromArray(out);
          };
          return new Slice(fix(slice.content), slice.openStart, slice.openEnd);
        },
      },
    }),
  ],
}));

// `x` (blocks, or their content) with `f` applied to every piece of text in it.
const mapText = <T,>(x: T, f: (s: string) => string): T =>
  (Array.isArray(x)
    ? x.map((y) => mapText(y, f))
    : x && typeof x === "object"
      ? Object.fromEntries(Object.entries(x).map(([k, v]) => [k, k === "text" && typeof v === "string" ? f(v) : k === "props" || k === "styles" ? v : mapText(v, f)]))
      : x) as T;

// Markdown as blocks (lib/markdown reads the structure, BlockNote the words):
// the way stored text and pasted text are both read.
export function readMarkdown(editor: Ed, md: string): RichBlock[] {
  const parse = (src: string) => mapText(editor.tryParseMarkdownToBlocks(src) as unknown as RichBlock[], keepSpaces);
  // A block's words: its content, and the pictures among them (with the words after those) as blocks to follow.
  const words = (text: string): { content: unknown[]; more: RichBlock[] } => {
    const parts = splitPictures(text);
    const own = parts[0]?.picture ? { content: [], more: [] } : line(parts.shift()?.text ?? "");
    const rest = parts.flatMap((p): RichBlock[] => {
      if (p.picture) return parse(p.text);
      const { content, more } = line(p.text);
      return [{ type: "paragraph", content }, ...more];
    });
    return { content: own.content, more: [...own.more, ...rest] };
  };
  const line = (text: string): { content: unknown[]; more: RichBlock[] } => {
    if (!text) return { content: [], more: [] };
    if (!hasInline(text)) return { content: [{ type: "text", text: text.replace(/\t/g, "    "), styles: {} }], more: [] };
    const bs = mapText(parse(inlineSource(text)), withoutStart);
    const [first, ...more] = bs;
    const own = first?.type === "paragraph" && Array.isArray(first.content);
    const content = own ? (first.content as { type?: string; text?: string }[]).filter((c) => c.type !== "text" || c.text) : [];
    return { content, more: own ? more : bs };
  };
  const build = (list: MdBlock[]): RichBlock[] =>
    list.flatMap((b, i): RichBlock[] => {
      if (b.kind === "raw") return parse(b.text);
      if (b.kind === "rule") return [{ type: "divider" }];
      if (b.kind === "code") return [{ type: "codeBlock", props: { language: b.lang || "text" }, content: b.text ? [{ type: "text", text: b.text, styles: {} }] : [] }];
      const { content, more } = words(b.text);
      if (b.kind === "text") return content.length ? [{ type: "paragraph", content }, ...more] : more;
      if (b.kind === "heading") return [{ type: "heading", props: { level: b.n }, content }, ...more];
      const type = { bullet: "bulletListItem", number: "numberedListItem", task: "checkListItem", quote: "quote" }[b.kind];
      // A list not starting at 1 keeps its first number.
      const props = b.kind === "task" ? { checked: !!b.checked } : b.kind === "number" && b.n !== 1 && list[i - 1]?.kind !== "number" ? { start: b.n } : {};
      return [{ type, props, content, children: [...more, ...build(b.children)] }];
    });
  return build(readMarkdownTree(md));
}

/**
 * Pastes copied text as markdown when it is markdown (lib/markdown), whatever
 * program it came from; false = left to BlockNote's own handling (its own
 * blocks, files, HTML with structure, code from a code editor, or a paste
 * into a code block, which stays text).
 */
export function pasteMarkdown(editor: Ed, data: DataTransfer | null): boolean {
  if (!data || data.types.includes("blocknote/html")) return false;
  const md = data.getData("text/markdown");
  const text = md || data.getData("text/plain");
  if (!text.trim() || editor.getTextCursorPosition().block.type === "codeBlock") return false;
  const vscode = data.getData("vscode-editor-data");
  if (vscode) {
    let mode: unknown;
    try {
      mode = JSON.parse(vscode)?.mode;
    } catch {
      /* not VS Code's: read as text */
    }
    // Source code copied from VS Code stays a code block of its language.
    if (typeof mode === "string" && !["markdown", "mdx", "plaintext"].includes(mode)) return false;
  } else {
    const html = data.getData("text/html");
    if (html && !md && !isMarkdown(text, html)) return false;
  }
  const html = editor.blocksToFullHTML(mapText(readMarkdown(editor, text), markSpaces) as never);
  if (!html) return false;
  editor.pasteHTML(html, true);
  return true;
}
