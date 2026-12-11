/*
 * The app's few hand-drawn icons, as inline SVG components (the stock ones are
 * Material Symbols via components/Icon). JSX attributes are SVG's own,
 * camelCased (strokeWidth = stroke-width).
 */

/**
 * Day-page calendar showing today's date: the 일일 관리 icon (일정 uses the
 * stock calendar icon). Drawn like Material Symbols' rounded "calendar_today" -
 * an outlined page with two rings and a header line, monochrome in the text
 * colour (currentColor) so it sits with the other menu icons - with the day
 * number written inside. The date is read when drawn, so it updates on the
 * next re-render after midnight.
 * `size`: px, or a CSS length ("1.25em" in the page header, like the stock
 * page icons, so every header icon is the same size).
 * Used by: app/nav (menu), features/daily/Daily.
 */
export function DailyIcon({ size = 18 }: { size?: number | string }) {
  const day = new Date().getDate();
  return (
    <svg className="icon" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
      <g fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
        <rect x="4" y="5" width="16" height="16" rx="2.5" />
        <path d="M4 9.5H20M8.5 3V6.5M15.5 3V6.5" />
      </g>
      <text x="12" y="18.4" textAnchor="middle" fontSize={day >= 10 ? 8.4 : 9} fontWeight="700" fill="currentColor" fontFamily="system-ui, sans-serif">{day}</text>
    </svg>
  );
}

/**
 * App mark: a journal being written with a pencil, as a flat Material
 * Symbols-style glyph on transparency - the journal outlined (with a spine
 * band and a label line, its right edge cut away along the pencil) and a
 * solid pencil. Same glyph as src-tauri/icons/app-icon.svg (and
 * public/favicon.svg). The colour is the fixed brand blue #4a78f0 rather than
 * var(--accent), so it matches the taskbar/launcher icon and stays above
 * 3:1 contrast on both the light and dark sidebars (--side). No ids, so any number of
 * copies can share a page.
 * Used by: app/Sidebar.
 */
export function AppLogo({ size = 24 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden="true">
      <g fill="#4a78f0">
        {/* journal: rounded outline, cut open on the right where the pencil passes */}
        <path d="M768,273.6V240A112,112 0 0 0 656,128H240A112,112 0 0 0 128,240V784A112,112 0 0 0 240,896H656A112,112 0 0 0 768,784V590.4L704,654.4V784A48,48 0 0 1 656,832H240A48,48 0 0 1 192,784V240A48,48 0 0 1 240,192H656A48,48 0 0 1 704,240V337.6Z" />
        {/* spine band and label line */}
        <path d="M288,160V864M416,352H592" fill="none" stroke="#4a78f0" strokeWidth="64" strokeLinecap="round" />
        {/* pencil: body with tip, then the eraser cap; the thin stroke rounds the corners */}
        <path d="M438.5,761.5L489.4,617.3L745.4,361.3L838.7,454.6L582.7,710.6ZM770.8,335.8L830.2,276.4L923.6,369.8L864.2,429.2Z" stroke="#4a78f0" strokeWidth="12" strokeLinejoin="round" />
      </g>
    </svg>
  );
}
