import { parseBlocks } from "../lib/rich";

// Puts edits made here on top of a change from outside, block by block
// (components/RichEditor). Plain data in and out, no editor needed.

export type Doc = { type: string; content?: unknown; children?: unknown[] }[];
// A new editor always holds one empty paragraph: that counts as "no text" (stored as "").
export const isEmptyDoc = (blocks: Doc) =>
  blocks.length === 0 || (blocks.length === 1 && blocks[0].type === "paragraph" && (!Array.isArray(blocks[0].content) || blocks[0].content.length === 0) && !(blocks[0].children?.length));

// A stored text as a tree of blocks by id: each block's own JSON (without its
// children), its parent (null = top level) and the order of each block's
// children. null when it is not blocks that all have ids, each once (plain
// text or markdown from before the editor, blocks put together by code).
type Block = Record<string, unknown>;
type Tree = { own: Map<string, Block>; parent: Map<string, string | null>; kids: Map<string | null, string[]> };
export function treeOf(v: string): Tree | null {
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
export function mergeDocs(base: string, baseHere: string, theirs: string, mine: string): string | null {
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
