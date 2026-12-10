import { useState } from "react";
import { getWeekStart, WeekStart } from "../../lib/date";
import { useWeekStartSetting } from "../../lib/weekStart";
import { orderNav, useHiddenNav, useNavOrder } from "../../app/navPrefs";
import { NAV } from "../../app/nav";
import { setTheme, Theme, useThemeSetting } from "../../lib/theme";
import { swapped } from "./listEdit";
import { ColorDialog } from "../../components/ColorField";
import { DEFAULT_PALETTE, PALETTE_MAX, usePalette } from "../../lib/colors";
import { Icon } from "../../components/Icon";
import arrowUpIcon from "@material-symbols/svg-400/rounded/arrow_upward.svg?raw";
import arrowDownIcon from "@material-symbols/svg-400/rounded/arrow_downward.svg?raw";

// The 일반 (general) settings tab: theme, first day of the week, the colour
// palette, and the sidebar menu (hide items, change their order). Each setting is a synced
// preference handled by its lib/app module; this file only draws the controls.
// Shown by: Settings.

/** Theme, week start and sidebar-menu cards; every change is saved at once. */
export default function GeneralSection() {
  const { saved, save } = useWeekStartSetting();
  // Nothing saved yet: show the default the app is using.
  const value = saved ?? getWeekStart();
  const opts: [WeekStart, string][] = [[0, "일요일"], [1, "월요일"]];
  const { hidden, save: saveHidden } = useHiddenNav();
  const [order, setOrder] = useNavOrder();
  // The menu in its current order (`order` = saved paths; empty = default order).
  const nav = orderNav(NAV, order);
  // Swap entry i with its neighbour (d = -1 up, +1 down) and save the full order.
  const move = (i: number, d: number) => {
    const next = swapped(nav.map(([to]) => to), i, d);
    if (next) setOrder(next);
  };
  const theme = useThemeSetting();
  const themes: [Theme, string][] = [["light", "기본"], ["dark", "다크"], ["system", "기기 설정 따르기"]];
  return (
    <div className="stack">
    <div className="card section">
      <div className="section-title">테마</div>
      <div className="faint small" style={{ marginTop: -6, marginBottom: 10 }}>같은 프로필의 모든 기기에 동기화됩니다. 기기마다 다르게 쓰려면 "기기 설정 따르기"를 고르세요.</div>
      <div className="row">
        {themes.map(([v, label]) => (
          <label key={v} className="row">
            <input type="radio" name="theme" checked={theme === v} onChange={() => setTheme(v)} />
            {label}
          </label>
        ))}
      </div>
    </div>
    <div className="card section">
      <div className="section-title">한 주의 시작</div>
      <div className="faint small" style={{ marginTop: -6, marginBottom: 10 }}>일기·일정·업무·일일 관리의 주간·월간 보기가 이 요일부터 시작합니다. 목표의 주간 기록은 국제 표준(ISO) 주를 따라 항상 월요일부터입니다.</div>
      <div className="row">
        {opts.map(([v, label]) => (
          <label key={v} className="row">
            <input type="radio" name="week-start" checked={value === v} onChange={() => save(v)} />
            {label}
          </label>
        ))}
      </div>
    </div>
    <PaletteCard />
    <div className="card section">
      <div className="section-title">사이드바 메뉴</div>
      <div className="faint small" style={{ marginTop: -6, marginBottom: 10 }}>쓰지 않는 메뉴는 끄면 사이드바에서 숨겨집니다. 기록은 그대로 남고, 다시 켜면 보입니다. 오른쪽의 위·아래 화살표로 순서를 바꿉니다.</div>
      <div className="list">
        {nav.map(([to, icon, label], i) => (
          <div key={to} className="list-row">
            <label className="row grow click" style={{ minWidth: 0 }}>
              <input type="checkbox" checked={!hidden.includes(to)} onChange={(e) => saveHidden(e.target.checked ? hidden.filter((h) => h !== to) : [...hidden, to])} />
              <span className="nav-icon">{icon}</span>
              {label}
            </label>
            <button className="icon-btn" disabled={i === 0} onClick={() => move(i, -1)} aria-label={`${label} 위로`} title="위로"><Icon svg={arrowUpIcon} size={20} /></button>
            <button className="icon-btn" disabled={i === nav.length - 1} onClick={() => move(i, 1)} aria-label={`${label} 아래로`} title="아래로"><Icon svg={arrowDownIcon} size={20} /></button>
          </div>
        ))}
        {order.length > 0 && (
          <button className="btn sm ghost" style={{ marginTop: 8 }} onClick={() => setOrder([])}>기본 순서로</button>
        )}
      </div>
    </div>
    </div>
  );
}

/**
 * The colour palette (lib/colors): the fixed colours offered wherever a colour
 * is picked. A press on a colour changes or deletes it; "+" adds one. Colours
 * already given to items stay as they are.
 */
function PaletteCard() {
  const [palette, save] = usePalette();
  // The colour being edited: its index, or "new".
  const [edit, setEdit] = useState<number | "new" | null>(null);
  const same = palette.length === DEFAULT_PALETTE.length && palette.every((c, i) => c === DEFAULT_PALETTE[i]);
  const apply = (hex: string) => {
    if (edit === "new") save(palette.includes(hex) ? palette : [...palette, hex]);
    else if (edit !== null) save(palette.map((c, i) => (i === edit ? hex : c)).filter((c, i, a) => a.indexOf(c) === i));
  };
  return (
    <div className="card section">
      <div className="section-title">색 팔레트</div>
      <div className="faint small" style={{ marginTop: -6, marginBottom: 10 }}>색을 고르는 곳마다 먼저 보이는 색입니다. 눌러서 바꾸거나 지웁니다. 팔레트를 바꿔도 이미 색을 정한 항목은 그대로입니다.</div>
      <div className="colors wrap">
        {palette.map((c, i) => <span key={c} role="button" tabIndex={0} className="color-dot" title={c} aria-label={`${c} 바꾸기`} style={{ background: c }} onClick={() => setEdit(i)} onKeyDown={(e) => e.key === "Enter" && setEdit(i)} />)}
        {palette.length < PALETTE_MAX && <button className="color-more" onClick={() => setEdit("new")}><span className="color-more-dot" />색 추가</button>}
      </div>
      {!same && <button className="btn sm ghost" style={{ marginTop: 8 }} onClick={() => save(DEFAULT_PALETTE)}>기본 팔레트로</button>}
      {edit !== null && (
        <ColorDialog
          title={edit === "new" ? "팔레트에 색 추가" : "팔레트 색 바꾸기"}
          value={edit === "new" ? null : palette[edit]}
          onApply={apply}
          onClose={() => setEdit(null)}
          extra={edit !== "new" && palette.length > 1 && <button className="btn danger" onClick={() => { save(palette.filter((_, i) => i !== edit)); setEdit(null); }}>팔레트에서 빼기</button>}
        />
      )}
    </div>
  );
}
