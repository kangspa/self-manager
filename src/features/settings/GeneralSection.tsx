import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import { getVersion } from "@tauri-apps/api/app";
import { getWeekStart, WeekStart } from "../../lib/date";
import { useWeekStartSetting } from "../../lib/weekStart";
import { barNav, orderNav, useHiddenNav, useNavOrder } from "../../app/navPrefs";
import { NAV } from "../../app/nav";
import { setTheme, Theme, useThemeSetting } from "../../lib/theme";
import { swapped } from "./listEdit";
import { ColorDialog } from "../../components/ColorField";
import { DEFAULT_PALETTE, PALETTE_MAX, usePalette } from "../../lib/colors";
import { MoveButtons, run } from "../../components/ui";
import { api, ResetPreview } from "../../lib/api";
import { useMediaQuery } from "../../lib/hooks";
import { isAndroid } from "../../lib/platform";
import ResetDialog from "./ResetDialog";
import { RadiusSlider } from "../../components/RadiusSlider";

// The 일반 (general) settings tab: theme, first day of the week, the colour
// palette, how round text blocks are, the sidebar menu (hide items, change their order), and the
// app's version and the reset button at the bottom. Each setting is a synced
// preference handled by its lib/app module; this file only draws the controls.
// Shown by: Settings.

/** Theme, week start, palette, block corner and sidebar-menu cards (every change is saved at once), then the version. */
export default function GeneralSection() {
  const { saved, save } = useWeekStartSetting();
  // Nothing saved yet: show the default the app is using.
  const value = saved ?? getWeekStart();
  const opts: [WeekStart, string][] = [[0, "일요일"], [1, "월요일"]];
  const { hidden, hide } = useHiddenNav();
  const [order, setOrder] = useNavOrder();
  // The menu in its current order (`order` = saved paths; empty = default order).
  const nav = orderNav(NAV, order);
  const narrow = useMediaQuery("(max-width: 760px)");
  const inBar = barNav(NAV, order, hidden).map(([to]) => to);
  // Swap entry i with its neighbour (d = -1 up, +1 down) and save the full order.
  const move = (i: number, d: number) => {
    const next = swapped(nav.map(([to]) => to), i, d);
    if (next) setOrder(next);
  };
  const theme = useThemeSetting();
  const themes: [Theme, string][] = [["light", "기본"], ["dark", "다크"], ["system", "기기 설정 따르기"]];
  return (
    <div className="stack">
    <div className="grid2">
    <div className="card section">
      <div className="section-title">테마</div>
      <div className="section-hint">같은 프로필의 모든 기기에 동기화됩니다. 기기마다 다르게 쓰려면 "기기 설정 따르기"를 고르세요.</div>
      <div className="row choice-row">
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
      <div className="section-hint">일기·일정·업무·일일 관리의 주간·월간 보기가 이 요일부터 시작합니다. 목표의 주간 기록은 국제 표준(ISO) 주를 따라 항상 월요일부터입니다.</div>
      <div className="row choice-row">
        {opts.map(([v, label]) => (
          <label key={v} className="row">
            <input type="radio" name="week-start" checked={value === v} onChange={() => save(v)} />
            {label}
          </label>
        ))}
      </div>
    </div>
    </div>
    <div className="grid2">
    <PaletteCard />
    <div className="card section">
      <div className="section-title">글 블록 모서리</div>
      <div className="section-hint">메모·일기 등 모든 글에서 배경색을 준 블록과 글자, 코드 블록의 모서리를 둥글게 합니다. 0이면 각진 네모입니다. 글 도구 모음의 배경 색에서도 바꿀 수 있습니다.</div>
      <RadiusSlider />
      <div className="radius-sample" aria-hidden>
        <div className="block">배경색을 준 블록</div>
        <div>글자 <span>배경색</span> 예시</div>
        <div className="code">코드 블록</div>
      </div>
    </div>
    </div>
    <div className="card section">
      <div className="section-title">메뉴 순서와 표시</div>
      <div className="section-hint">오른쪽의 위·아래 화살표로 순서를 바꿉니다. 켜 둔 메뉴 중 맨 위 4개("하단" 표시)가 휴대폰 화면 아래에 자동으로 들어갑니다. 쓰지 않는 메뉴는 끄면 숨겨지고, 기록은 그대로 남습니다.</div>
      <div className="list">
        {nav.map(([to, icon, label], i) => (
          <div key={to} className="list-row">
            <label className="row nowrap grow click" style={{ minWidth: 0 }}>
              <input type="checkbox" checked={!hidden.includes(to)} onChange={(e) => void hide(to, !e.target.checked)} />
              <span className="nav-icon">{icon}</span>
              <span className="ellipsis">{label}</span>
              {inBar.includes(to) && <span className="badge nav-mark">{narrow ? "하단" : "휴대폰 하단"}</span>}
            </label>
            <MoveButtons index={i} count={nav.length} label={label} onMove={(d) => move(i, d)} />
          </div>
        ))}
        {/* Always there, so the card below does not move with the first change. */}
        <button className="btn sm" style={{ marginTop: 10 }} disabled={order.length === 0} onClick={() => setOrder([])}>기본 순서로</button>
      </div>
    </div>
    <VersionCard />
    </div>
  );
}

/**
 * Which version of the app is running (tauri.conf.json's number, from the running
 * program itself), and "초기화" on a PC. A phone deletes the data with the app;
 * a portable exe leaves it behind.
 */
function VersionCard() {
  const [version, setVersion] = useState("");
  // Read before the dialog opens, so it does not grow under the pointer.
  const [reset, setReset] = useState<ResetPreview | null>(null);
  const nav = useNavigate();
  const openReset = async () => {
    const preview = await run(api.resetPreview);
    if (!preview) return;
    // The last open tab is a synced choice, and the backup syncs. Named in the
    // address this tab stays, and with it the dialog that says why a reset stopped.
    nav("/settings#general", { replace: true });
    setReset(preview);
  };
  useEffect(() => {
    getVersion().then(setVersion, () => setVersion("확인할 수 없음"));
  }, []);
  return (
    <div className="card section">
      <div className="section-title">프로그램 정보</div>
      <div className="row">
        <span className="muted">현재 버전</span><b className="tabnum">{version || "…"}</b>
        <span className="spacer" />
        {!isAndroid && <button className="btn sm danger" onClick={openReset}>초기화</button>}
      </div>
      {reset && <ResetDialog {...reset} onClose={() => setReset(null)} />}
    </div>
  );
}

/**
 * The colour palette (lib/colors): the fixed colours offered wherever a colour
 * is picked. A press on a colour changes or deletes it; "색 추가" adds one. Colours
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
      <div className="section-hint">색을 고르는 곳마다 먼저 보이는 색입니다. 눌러서 바꾸거나 지웁니다. 팔레트를 바꿔도 이미 색을 정한 항목은 그대로입니다.</div>
      <div className="colors wrap">
        {palette.map((c, i) => <button key={c} type="button" className="color-dot" title={c} aria-label={`${c} 바꾸기`} style={{ background: c }} onClick={() => setEdit(i)} />)}
      </div>
      <div className="btn-group" style={{ marginTop: 12 }}>
        <button className="btn sm" disabled={palette.length >= PALETTE_MAX} title={palette.length >= PALETTE_MAX ? `색은 ${PALETTE_MAX}개까지 둘 수 있습니다` : undefined} onClick={() => setEdit("new")}><span className="color-more-dot" />색 추가</button>
        <button className="btn sm" disabled={same} onClick={() => save(DEFAULT_PALETTE)}>기본 팔레트로</button>
      </div>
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
