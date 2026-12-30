import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { BlockNoteEditor } from "@blocknote/core";
import type { Attachment } from "../lib/api";
import { isHex, usePalette } from "../lib/colors";
import { safeInsets } from "../lib/safeArea";
import { ColorDialog } from "./ColorField";
import { Icon } from "./Icon";
import { RadiusSlider } from "./RadiusSlider";
import { useEscLayer } from "./ui";
import boldIcon from "@material-symbols/svg-400/rounded/format_bold.svg?raw";
import italicIcon from "@material-symbols/svg-400/rounded/format_italic.svg?raw";
import underlineIcon from "@material-symbols/svg-400/rounded/format_underlined.svg?raw";
import strikeIcon from "@material-symbols/svg-400/rounded/format_strikethrough.svg?raw";
import codeIcon from "@material-symbols/svg-400/rounded/code.svg?raw";
import attachIcon from "@material-symbols/svg-400/rounded/attach_file.svg?raw";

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

const BLOCK_TYPES: [string, string, Record<string, unknown>?][] = [
  ["paragraph", "본문"], ["heading", "제목 1", { level: 1 }], ["heading", "제목 2", { level: 2 }], ["heading", "제목 3", { level: 3 }],
  ["bulletListItem", "글머리 목록"], ["numberedListItem", "번호 목록"], ["checkListItem", "체크박스"], ["toggleListItem", "토글"], ["quote", "인용"], ["codeBlock", "코드"],
];

type Ed = BlockNoteEditor<any, any, any>; // eslint-disable-line @typescript-eslint/no-explicit-any

/** The full-screen editor's fixed toolbar. Buttons keep the text's selection (mousedown is not let through). */
export function Toolbar({ editor, upload, place, dialogOpen }: { editor: Ed; upload: (f: File) => Promise<Attachment>; place: (a: Attachment) => void; dialogOpen: React.MutableRefObject<boolean> }) {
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
