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
 * App mark: a pencil writing on an open book (a journal being kept) on the
 * blue-violet tile. Same artwork as src-tauri/icons/app-icon.svg (and
 * public/favicon.svg); gradient ids are "sm-" prefixed so they cannot clash
 * with other inline SVG on the page.
 * Used by: app/Sidebar.
 */
export function AppLogo({ size = 24 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden="true">
      <defs>
        <linearGradient id="sm-tile" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stopColor="#4f7cff" />
          <stop offset="1" stopColor="#6a3ff0" />
        </linearGradient>
      </defs>
      <rect x="32" y="32" width="960" height="960" rx="224" fill="url(#sm-tile)" />
      <g transform="translate(-44 -14)">
        {/* book: dark cover edge under two white pages, lines already written on the left */}
        <path d="M160 552V846C300 830 440 846 540 896C640 846 780 830 920 846V552C790 540 640 556 540 606C440 556 290 540 160 552Z" fill="#2b2685" />
        <path d="M540 588C462 536 330 516 196 532V808C330 794 462 812 540 860Z" fill="#fff" />
        <path d="M540 588C618 536 750 516 884 532V808C750 794 618 812 540 860Z" fill="#eef0ff" />
        <path d="M254 614C330 606 410 616 478 646M254 690C330 682 410 692 478 722M254 766C318 760 380 766 436 786" fill="none" stroke="#a9b2f2" strokeWidth="26" strokeLinecap="round" />
        <path d="M590 690C614 658 634 690 658 666S692 652 698 652" fill="none" stroke="#4b45c9" strokeWidth="20" strokeLinecap="round" strokeLinejoin="round" />
        {/* pencil, drawn along +x from its point, then tilted up-right */}
        <g transform="translate(700 650) rotate(-60)">
          <path d="M0 0L150-60H170V60H150Z" fill="#f7d9a8" />
          <path d="M0 0L50-20V20Z" fill="#2f2b4a" />
          <rect x="150" y="-60" width="230" height="120" fill="#ffb326" />
          <rect x="150" y="18" width="230" height="42" fill="#f08a1c" />
          <rect x="380" y="-62" width="60" height="124" fill="#d3d9e8" />
          <rect x="400" y="-62" width="12" height="124" fill="#9aa3bd" />
          <path d="M440-60H474A30 30 0 0 1 504-30V30A30 30 0 0 1 474 60H440Z" fill="#ff8fa6" />
        </g>
      </g>
    </svg>
  );
}
