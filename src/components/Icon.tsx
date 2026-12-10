import { CSSProperties } from "react";

/*
 * Material Symbols (Google Fonts icons, Apache-2.0, npm @material-symbols/svg-400),
 * "rounded" style, drawn as inline SVG in the text colour (currentColor).
 *
 * Each file imports only the icons it uses, as raw SVG text, so the bundle
 * carries just those (no icon font):
 *
 *   import editIcon from "@material-symbols/svg-400/rounded/edit.svg?raw";
 *   <Icon svg={editIcon} />
 *
 * Names are the ones on https://fonts.google.com/icons (spaces as "_"); the
 * "-fill" files ("home-fill.svg") are the filled variants.
 * User-chosen emoji (item icons picked in EmojiPicker) stay emoji; this is for
 * the app's own buttons, menus and marks.
 */

// "<svg … viewBox="0 -960 960 960"><path d="…"/></svg>" -> its viewBox and inner markup.
const parsed = new Map<string, { box: string; inner: string }>();
function parse(svg: string) {
  let p = parsed.get(svg);
  if (!p) {
    p = {
      box: svg.match(/viewBox="([^"]+)"/)?.[1] ?? "0 -960 960 960",
      inner: svg.replace(/^[\s\S]*?<svg[^>]*>/, "").replace(/<\/svg>\s*$/, ""),
    };
    parsed.set(svg, p);
  }
  return p;
}

/**
 * One icon. `size` in px (default 1.25em of the surrounding text, so it scales
 * with buttons); `label` makes it announced to screen readers (otherwise it
 * is decorative and hidden from them, like an icon next to a text label).
 */
export function Icon({ svg, size, label, className, style }: { svg: string; size?: number | string; label?: string; className?: string; style?: CSSProperties }) {
  const { box, inner } = parse(svg);
  const s = size ?? "1.25em";
  return (
    <svg
      className={`icon${className ? ` ${className}` : ""}`}
      width={s}
      height={s}
      viewBox={box}
      fill="currentColor"
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      style={style}
      // Static files from the icon package (bundled at build time), never user text.
      dangerouslySetInnerHTML={{ __html: (label ? `<title>${label.replace(/[<&>]/g, "")}</title>` : "") + inner }}
    />
  );
}
