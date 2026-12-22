// Markdown as people write and copy it, read into a tree of blocks.
//
// The editor's own markdown reader (BlockNote) is strict about layout: it cuts
// a nested line by one column or by the width of the marker above it,
// whichever fits, so the usual 2- or 4-space nesting under "1." or "- [ ]"
// loses levels, tabs count as one column, and Windows line ends hide lists and
// code fences altogether. It also drops runs of spaces and anything that
// looks like an HTML tag ("List<String>").
//
// So the structure is read here: which item a line belongs to is judged by
// comparing its indentation with the lines around it (2, 3, 4 columns or
// tabs, even mixed in one text). Only the inside of a line (bold, links) and
// tables are left to the editor's reader, with the text prepared by
// inlineSource. Nothing here knows the editor.
// Used by: components/RichEditor (pasting, and reading stored markdown).

// Stands for a space the way through HTML would drop (a private-use character;
// never stored: keepSpaces turns it back).
const GAP = "\uE9F3";

// Put before a text so its first characters mean nothing to the reader; removed again by withoutStart.
const START = "\uE9F4";
/** The text read back without the mark inlineSource put before it. */
export const withoutStart = (s: string) => s.replace(START, "");
// An ordinary space again where the reader must see one: beside * _ ~ (or
// "a  *  b" would turn italic) and after a bare address (or the next word joins it).
const seen = (s: string) => s.replace(/(?<!\n)\uE9F3(?=[*_~])|(?<=[*_~])\uE9F3|(?<=(?:https?:\/\/|www\.)[^\s<>\uE9F3]*)\uE9F3/g, " ");

/** `s` with the spaces HTML would drop (at its ends, runs of them) marked, for text on its way through HTML. */
export const markSpaces = (s: string) => s.replace(/^ +| +$|(?<=\n) +| +(?=\n)| {2,}/g, (m) => GAP.repeat(m.length));
/** The marked spaces as spaces again. */
export const keepSpaces = (s: string) => s.replaceAll(GAP, " ");

const FENCE = /^(`{3,}|~{3,})(.*)$/;
const HEADING = /^(#{1,6})(?:\s+(.*?))?(?:\s+#+)?$/;
const RULE = /^([-*_])\s*(\1\s*){2,}$/;
// "-", "*", "+" and the bullets other programs write; or "1." / "1)".
// Not ● and ○: people write them for done / not done, which one bullet would lose.
const MARKER = /^([-*+•◦▪▫‣·]|\d{1,3}[.)])(?:[ \t]+(.*))?$/;
// "[ ]", "[x]", "[]" at the start of an item, or a box character.
const TASK = /^(?:\[([ xXvV✓✔]?)\]|([☐☑☒]))(?:\s+(.*))?$/;
const TABLE_RULE = /^\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?$/;
// A date or a section number ("2026. 12. 22", "1.2. 개요"), not a list item.
const DATED = /^\d{1,4}\.\s*\d{1,2}\.(?!\d)/;
// "12. 25 성탄절": a date or the item "25 성탄절" of number 12; see isDateLine.
const MONTH_DAY = /^([2-9]|1[0-2])\.\s+(?:[12]?\d|3[01])(?:\s|$)/;

// The tags let through as HTML; any other "<word>" is text (a type, a placeholder).
const TAGS = "a|abbr|b|blockquote|br|code|del|details|div|em|figure|figcaption|h[1-6]|hr|i|img|ins|kbd|li|mark|ol|p|pre|s|small|span|strike|strong|sub|summary|sup|table|tbody|td|tfoot|th|thead|tr|u|ul|video";
// A line that starts a piece of HTML with a layout of its own.
const HTML_BLOCK = /^<(?:!--|\/?(?:blockquote|details|div|figure|h[1-6]|hr|li|ol|p|pre|summary|table|tbody|td|tfoot|th|thead|tr|ul)[\s/>])/i;
// Pieces whose inside must stay as written: a tag (with the address in it), an
// escaped character, a code span, the address of a link, a bare address.
const FIXED = new RegExp(
  `</?(?:${TAGS})(?:\\s[^<>]*)?/?>|` + /\\[\s\S]|(`+)(?!`)[\s\S]*?[^`]\1(?!`)|\]\((?:[^()\s]|\([^()\s]*\))*(?:\s+(?:"[^"]*"|'[^']*'))?\)|<?(?:https?:\/\/|www\.)[^\s<>]+>?/.source,
  "gi",
);
// A picture (alone or inside a link: groups 2 and 3), or a piece it may not be looked for in: code, an escaped mark.
const PIC = /!\[[^\]\n]*\]\((?:[^()\s]|\([^()\s]*\))+(?:\s+"[^"\n]*")?\)|<img\s[^<>]*>/.source;
const PICTURES = new RegExp(`\\\\[\\s\\S]|(\`+)(?!\`)[\\s\\S]*?[^\`]\\1(?!\`)|\\[(${PIC})\\]\\([^()\\s]*\\)|(${PIC})`, "gi");
const ENTITIES: Record<string, string> = { "&nbsp;": " ", "&amp;": "&", "&lt;": "\\<", "&gt;": "\\>", "&quot;": '"', "&#39;": "'" };

const gaps = (s: string) => markSpaces(s.replace(/\t/g, "    "));

// Ordinary text between the fixed pieces.
function plain(s: string): string {
  return (
    s
      .replace(/&(?:nbsp|amp|lt|gt|quot|#39);/g, (m) => ENTITIES[m])
      .replace(/\\?<(?:[^<>\n]*>)?/g, (m) => (m[0] === "\\" || m.startsWith("<!--") ? m : `\\${m}`))
      // An underscore inside a word (파일_이름) is part of the name, not italics.
      .replace(/(?<![\p{L}\p{N}_])[\p{L}\p{N}]+(?:_+[\p{L}\p{N}]+)+/gu, (m) => m.replaceAll("_", "\\_"))
      // 3*4*5 is arithmetic.
      .replace(/(?<=\d)\*(?=\d)/g, "\\*")
  );
}

/**
 * The text of one block (lines joined by "\n") for the editor's markdown
 * reader: on one line, its spacing and names protected, and never taken for
 * a heading, list or rule. The result has marked spaces (see keepSpaces).
 */
export function inlineSource(text: string): string {
  let out = "";
  let at = 0;
  for (const m of text.matchAll(FIXED)) {
    let piece = m[0];
    if (m[1]) piece = piece.replace(/\n/g, " ");
    else if (/^<\/?[a-z]/i.test(piece)) piece = piece.replace(/\s+/g, " ");
    // A backslash at the end of a line is markdown's line break, but part of
    // the text in a shell command ("run \\") or a Windows path.
    else if (piece === "\\\n") piece = /\s$|[a-z]:\\/i.test(text.slice(text.lastIndexOf("\n", m.index - 1) + 1, m.index)) ? "\\\\\n" : "\n";
    out += plain(text.slice(at, m.index)) + piece;
    at = m.index + m[0].length;
  }
  return START + seen(gaps(out + plain(text.slice(at)))).replace(/\n/g, "<br>");
}

/**
 * A block's text cut at its pictures: in the editor a picture is a block of
 * its own, and the reader drops one that stands among words.
 */
export function splitPictures(text: string): { text: string; picture: boolean }[] {
  const out: { text: string; picture: boolean }[] = [];
  let at = 0;
  for (const m of text.matchAll(PICTURES)) {
    const picture = m[2] ?? m[3];
    if (!picture) continue;
    out.push({ text: text.slice(at, m.index).trim(), picture: false }, { text: picture, picture: true });
    at = m.index + m[0].length;
  }
  out.push({ text: at ? text.slice(at).trim() : text, picture: false });
  return out.filter((p, i) => p.text || (i === 0 && out.length === 1));
}

/** Whether a text has anything for the editor's reader to do; plain words need no reading. */
export const hasInline = (text: string) => /[\\`*_~[\]<&]|https?:|www\./i.test(text);

type Line = { indent: number; text: string; raw: string };

// The width of the space before the text (tabs stop every 4 columns).
function measure(raw: string): Line {
  let indent = 0;
  let i = 0;
  for (; i < raw.length; i++) {
    const c = raw[i];
    if (c === "\t") indent += 4 - (indent % 4);
    else if (c === " " || c === "\u00a0") indent += 1;
    else if (c === "\u3000") indent += 2;
    else break;
  }
  return { indent, text: raw.slice(i), raw };
}

// `raw` without its first `cols` columns of space (fewer when it has fewer).
function cut(raw: string, cols: number): string {
  let col = 0;
  let i = 0;
  for (; i < raw.length && col < cols; i++) {
    const c = raw[i];
    if (c === "\t") {
      const next = col + 4 - (col % 4);
      // A tab reaching past the cut leaves the rest of it as spaces.
      if (next > cols) return " ".repeat(next - cols) + raw.slice(i + 1);
      col = next;
    } else if (c === " " || c === "\u00a0") col += 1;
    else break;
  }
  return raw.slice(i);
}

const splitLines = (s: string): Line[] => s.replace(/\r\n?|[\u2028\u2029]/g, "\n").replace(/[\ufeff\u200b]/g, "").split("\n").map(measure);

const isItem = (t: string) => MARKER.test(t) && !RULE.test(t) && !DATED.test(t);

// A table's row for the editor's reader: the words of each cell protected, the
// spaces that only line the columns up dropped, its own marks (| and "\\|") left alone.
const tableRow = (row: string) => withoutStart(inlineSource(row.replace(/(?<![ \t\\])[ \t]*\|[ \t]*/g, " | ").trim())).replaceAll("<br>", " ");
// Whether `lines[i]` starts a table (the next line is its "|---|---|" row).
const isTable = (lines: Line[], i: number) => lines[i].text.includes("|") && i + 1 < lines.length && lines[i + 1].text.includes("|") && TABLE_RULE.test(lines[i + 1].text.trim());

// How many columns deeper than an item another one must start to be inside
// it. One column is taken for a slip of the hand, unless the text nests one
// column at a time all the way.
function minStep(lines: Line[]): number {
  const seen = new Set<number>();
  let fence = "";
  for (const l of lines) {
    const f = l.text.match(FENCE);
    if (fence) {
      if (f && f[1][0] === fence[0] && f[1].length >= fence.length && !f[2].trim()) fence = "";
    } else if (f) fence = f[1];
    else if (isItem(l.text)) seen.add(l.indent);
  }
  if (!seen.size) return 2;
  const low = Math.min(...seen);
  const steps = [...seen].map((n) => n - low);
  return steps.includes(1) && steps.every((n) => n < 2 || steps.includes(n - 1)) ? 1 : 2;
}

/**
 * One block of a markdown text. `text`: its words, inline marks still in them
 * (for "code" the code itself; for "raw", a table or HTML, its source).
 */
export type MdBlock = {
  kind: "text" | "heading" | "bullet" | "number" | "task" | "quote" | "code" | "rule" | "raw";
  text: string;
  /** heading: 1-6; number: the number written. */
  n?: number;
  checked?: boolean;
  lang?: string;
  children: MdBlock[];
};

// Quotes inside quotes are read this deep; further ">" stay as text (thousands in a row would overflow the stack).
const QUOTE_DEPTH = 8;

/** Reads markdown into blocks, items inside the item they are written under. `depth`: how many quotes it is in. */
export function readMarkdownTree(src: string, depth = 0): MdBlock[] {
  const all = splitLines(src);
  // Text copied out of an indented place: the space every line shares is not its own.
  const base = all.reduce((low, l) => (l.text ? Math.min(low, l.indent) : low), Infinity);
  const lines = base > 0 && base !== Infinity ? all.map((l) => measure(cut(l.raw, base))) : all;
  const step = minStep(lines);
  // Months written before a day on more than one line: dates, as a list never
  // repeats a number other than 1.
  const months = lines.map((l) => l.text.match(MONTH_DAY)?.[1]).filter((m, i, a) => m && a.indexOf(m) !== i);
  const isDateLine = (t: string) => months.includes(t.match(MONTH_DAY)?.[1]) && MONTH_DAY.test(t);
  const root: MdBlock[] = [];
  // The items open around the current line, outermost first, with the column each one's marker is at.
  const open: { indent: number; block: MdBlock }[] = [];
  // The text the next line goes on in (Shift+Enter): the last item or paragraph, until anything else comes.
  let going: { block: MdBlock; indent: number; item: boolean } | null = null;

  // The list of blocks a line at `indent` belongs to, leaving the items it is not inside of.
  const place = (indent: number) => {
    while (open.length && indent < open[open.length - 1].indent + step) open.pop();
    return open.length ? open[open.length - 1].block.children : root;
  };
  const add = (indent: number, b: Omit<MdBlock, "children">) => {
    const block: MdBlock = { ...b, children: [] };
    place(indent).push(block);
    going = null;
    return block;
  };
  // A code block whose opening fence is on line i, into `block`; the index after its end.
  const code = (i: number, mark: string, block: MdBlock) => {
    const indent = lines[i].indent;
    const body: string[] = [];
    for (i++; i < lines.length; i++) {
      const f = lines[i].text.match(FENCE);
      if (f && f[1][0] === mark[0] && f[1].length >= mark.length && !f[2].trim()) {
        i++;
        break;
      }
      // Code keeps its own indentation: only the fence's is taken off.
      body.push(cut(lines[i].raw, indent));
    }
    block.text = body.join("\n");
    return i;
  };
  const isFence = (t: string) => {
    const f = t.match(FENCE);
    return f && !(f[1][0] === "`" && f[2].includes("`")) ? f : null;
  };

  for (let i = 0; i < lines.length; ) {
    const { indent } = lines[i];
    const text = lines[i].text.trimEnd();
    if (!text) {
      going = null;
      i++;
      continue;
    }
    const fence = isFence(text);
    if (fence) {
      i = code(i, fence[1], add(indent, { kind: "code", text: "", lang: fence[2].trim().split(/\s/)[0] }));
      continue;
    }
    // A title underlined with === or ---, under one line of plain text.
    const last = going as { block: MdBlock; indent: number; item: boolean } | null;
    if (last && !last.item && /^(=+|-{2,})$/.test(text) && !last.block.text.includes("\n")) {
      last.block.kind = "heading";
      last.block.n = text[0] === "=" ? 1 : 2;
      last.block.text = last.block.text.trim();
      going = null;
      i++;
      continue;
    }
    const h = text.match(HEADING);
    if (h) {
      add(indent, { kind: "heading", n: h[1].length, text: h[2] ?? "" });
      i++;
      continue;
    }
    if (RULE.test(text)) {
      add(indent, { kind: "rule", text: "" });
      i++;
      continue;
    }
    if (isTable(lines, i)) {
      const rows = [tableRow(text), lines[i + 1].text.trim()];
      for (i += 2; i < lines.length && lines[i].text.includes("|"); i++) rows.push(tableRow(lines[i].text.trim()));
      add(indent, { kind: "raw", text: rows.join("\n") });
      continue;
    }
    if (HTML_BLOCK.test(text)) {
      const html: string[] = [];
      for (; i < lines.length && lines[i].text.trim(); i++) html.push(lines[i].raw);
      add(indent, { kind: "raw", text: html.join("\n").trimStart() });
      continue;
    }
    if (text.startsWith(">") && depth < QUOTE_DEPTH) {
      const inner: string[] = [];
      for (; i < lines.length && lines[i].text.startsWith(">"); i++) inner.push(lines[i].text.replace(/^>[ \t]?/, ""));
      const kids = readMarkdownTree(inner.join("\n"), depth + 1);
      const quote = add(indent, { kind: "quote", text: "" });
      // Its own words are the paragraphs it starts with; a list and what follows goes under it.
      const rest = kids.findIndex((k) => k.kind !== "text");
      quote.text = kids.slice(0, rest < 0 ? undefined : rest).map((k) => k.text).join("\n\n");
      if (rest >= 0) quote.children = kids.slice(rest);
      continue;
    }
    const item = isItem(text) && !isDateLine(text) ? text.match(MARKER) : null;
    const rest = item ? item[2] ?? "" : text;
    const task = rest.match(TASK);
    if (item || task) {
      const words = task ? task[3] ?? "" : rest;
      const number = !task && item ? parseInt(item[1], 10) : NaN;
      const f = !task && isFence(words);
      const block = add(indent, {
        kind: task ? "task" : isNaN(number) ? "bullet" : "number",
        text: f ? "" : words,
        ...(task ? { checked: task[2] ? task[2] !== "☐" : !!task[1]?.trim() } : {}),
        ...(isNaN(number) ? {} : { n: number }),
      });
      open.push({ indent, block });
      if (f) {
        // "- ```js": a code block straight in the item.
        const c: MdBlock = { kind: "code", text: "", lang: f[2].trim().split(/\s/)[0], children: [] };
        block.children.push(c);
        i = code(i, f[1], c);
        continue;
      }
      going = { block, indent, item: true };
      i++;
      continue;
    }
    // A line right under a text goes on in it: deeper than an item's marker, or beside a paragraph.
    if (last && (last.item ? indent >= last.indent + step : place(indent) === place(last.indent))) {
      last.block.text += `\n${last.item || open.length ? "" : " ".repeat(indent)}${text}`;
      i++;
      continue;
    }
    const inside = place(indent) !== root;
    // Space at the start of a line is kept where no list explains it.
    going = { block: add(indent, { kind: "text", text: (inside ? "" : " ".repeat(indent)) + text }), indent, item: false };
    i++;
  }
  return root;
}

// Marks that only markdown has.
// ([ \t], not \s: over the empty lines of a copied sheet, \s would take seconds.)
const HARD = /^[ \t]*(#{1,6}[ \t]+\S|(`{3,}|~{3,})|[-*+][ \t]+\[[ xX]?\]|\|?[ \t]*:?-{2,}:?[ \t]*\|)|\*\*\S(?:[^\n]*?\S)?\*\*|~~\S[^\n]*?~~|\[[^\]\n]+\]\(\S+?\)/m;
// Marks plain text may have too: lists, quotes, rules, code words.
const SOFT = /^[ \t]*([-*+•◦▪‣][ \t]+\S|\d{1,3}[.)][ \t]+\S|>[ \t]?\S|([-*_])[ \t]*(\2[ \t]*){2,}$)|`[^`\n]+`/m;
// HTML with structure of its own (not the coloured lines of a code editor, or a page showing raw text).
const STRUCTURE = /<(?:(?:ul|ol|li|h[1-6]|table|strong|b|em|i|blockquote|img)[\s>]|a\s[^>]*href)/i;

/**
 * Whether copied text is to be read as markdown though the same copy also has
 * HTML: when it has marks only markdown has, or some marks while the HTML has
 * no structure to lose. Used by: components/RichEditor (paste).
 */
export function isMarkdown(text: string, html: string): boolean {
  if (HARD.test(text)) return true;
  return SOFT.test(text) && !STRUCTURE.test(html);
}
