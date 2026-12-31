import { readStore, removeStore } from "../../lib/storage";
import { ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useTauriEvent } from "../../lib/events";
import { api, DeviceSettings, onChange, ProfileList, SyncStatus } from "../../lib/api";
import { fmtTs } from "../../lib/date";
import { confirmDialog, run, SteadyText, toast } from "../../components/ui";
import { describe } from "../../app/SyncConflict";
import FileSyncCard from "./FileSyncCard";
import ProfilesCard from "./ProfilesCard";
import { LOGIN_NEW_PROFILE } from "../../lib/profiles";
import { Icon } from "../../components/Icon";
import saveIcon from "@material-symbols/svg-400/rounded/save.svg?raw";
import cloudUploadIcon from "@material-symbols/svg-400/rounded/cloud_upload.svg?raw";
import syncIcon from "@material-symbols/svg-400/rounded/sync.svg?raw";
import refreshIcon from "@material-symbols/svg-400/rounded/refresh.svg?raw";

// The 백업·동기화 (backup & sync) settings tab. Top to bottom:
//   - 저장 상태: when the live DB, the manual save on this device and the
//     Google Drive backup were saved, and whose content is newer.
//   - Save buttons (manual save, Drive backup, sync now) and load buttons
//     (overwrite the current data with the manual save or the Drive backup).
//   - FileSyncCard (attachments), auto backup / auto load switches,
//     ProfilesCard (accounts), and Google login / logout.
// All the work is done in Rust (api.syncStatus, api.driveBackup, api.syncNow,
// ...); a sync that needs the user to choose a side returns "needs_choice"
// (no toast then): the choice dialog is app/SyncConflict. Shown by: Settings.

/** A badge comparing a saved copy's content time `a` with the current data's `b` (same / newer / older). */
function Same({ a, b }: { a?: number | null; b?: number | null }) {
  if (!a || !b) return null;
  return a === b ? <span className="badge ok">현재 화면과 같음</span> : a > b ? <span className="badge warn">현재보다 최신 내용</span> : <span className="badge">현재보다 이전 내용</span>;
}

/** A time in the 저장 상태 table: on a phone always two lines high, as a date with a time is ("없음" is one). */
const When = ({ children }: { children: ReactNode }) => <div className="sync-when">{children}</div>;

/**
 * The backup & sync tab. `st` = the sync status from Rust (times, login,
 * Drive info), `dev` = device settings (platform, data folder, Google client).
 */
export default function SyncSection() {
  const [st, setSt] = useState<SyncStatus | null>(null);
  const [dev, setDev] = useState<DeviceSettings | null>(null);
  // The key of the action running ("manual", "drive-up", "login", ...); buttons are disabled meanwhile.
  const [busy, setBusy] = useState<string | null>(null);
  const [profiles, setProfiles] = useState<ProfileList | null>(null);
  const loadProfiles = useCallback(
    () =>
      api.profileList().then(setProfiles, (e) => {
        toast(String(e), "error");
        // The tab waits for the first list: an empty one, so the rest still shows.
        setProfiles((p) => p ?? { active: "", profiles: [] });
      }),
    [],
  );
  // How many Google Drive queries are running ("확인 중…" until the first answer).
  const [asking, setAsking] = useState(0);

  // Requests finish out of order (a Drive query is slow, the others are not),
  // so each part of the screen takes only its newest answer: the status from
  // the newest request, the Drive info from the newest Drive query - and Drive
  // info only from the same login as the status shown.
  // Each request gets a number from `issued`; the *Shown refs hold the number
  // of the newest answer used for each part, so an older answer arriving
  // later is ignored for that part.
  const cur = useRef<SyncStatus | null>(null);
  const issued = useRef(0);
  const shown = useRef(0);
  const driveShown = useRef(0);
  const devShown = useRef(0);
  // Merge answer number `n` into the screen: its status if it is the newest,
  // its Drive part if it is the newest Drive query of the same login session
  // (otherwise the Drive part already shown is kept, or cleared on another login).
  const show = useCallback((n: number, s: SyncStatus, withDrive: boolean) => {
    const p = cur.current;
    let next = s;
    if (n > shown.current) shown.current = n;
    else if (p) next = p;
    const driveFrom = withDrive && n > driveShown.current && s.session === next.session ? s : p && p.session === next.session ? p : null;
    if (driveFrom === s) driveShown.current = n;
    next = { ...next, drive: driveFrom?.drive ?? null, drive_error: driveFrom?.drive_error ?? null };
    cur.current = next;
    setSt(next);
  }, []);
  // Re-read status and device settings; `withDrive` also asks Google Drive (slow, needs network).
  const load = useCallback(async (withDrive: boolean) => {
    const n = ++issued.current;
    if (withDrive) setAsking((k) => k + 1);
    const [s, d] = await Promise.all([api.syncStatus(withDrive).catch((e) => (toast(String(e), "error"), null)), api.deviceSettings()]).finally(() => withDrive && setAsking((k) => k - 1));
    if (s) show(n, s, withDrive);
    // Only requests that read the device settings count here (the light ones
    // on DB changes do not), so the first answer always lands.
    if (n > devShown.current) {
      devShown.current = n;
      setDev(d);
    }
  }, [show]);
  useEffect(() => {
    loadProfiles();
    // The local part first: the tab shows at once and only the Drive times follow.
    load(false);
    load(true);
    // Keep the "자동 저장" time live while this screen is open.
    const off = onChange(() => {
      const n = ++issued.current;
      api.syncStatus(false).then((s) => show(n, s, false));
    });
    return () => off();
  }, [load, show, loadProfiles]);
  // The session can end in the background (expired login during an auto
  // sync): show the logged-out state and the 구글 로그인 button right away.
  useTauriEvent("google-session-ended", () => {
    load(false);
    loadProfiles();
  });
  useTauriEvent("profile-updated", () => loadProfiles());

  // Run one button's action (`run` toasts `ok` or the error), then reload;
  // Drive and login actions re-query Drive too.
  const act = async (key: string, fn: () => Promise<unknown>, ok: string) => {
    setBusy(key);
    await run(fn, ok);
    setBusy(null);
    load(key.startsWith("drive") || key === "login");
  };

  // A profile just added opens here: start its Google login right away (once).
  const loaded = !!st && !!dev;
  useEffect(() => {
    if (!loaded) return;
    // Set by lib/profiles addProfile: a new profile starts on the Google login.
    const pending = readStore("session", LOGIN_NEW_PROFILE) === "1";
    removeStore("session", LOGIN_NEW_PROFILE);
    if (pending && !st?.logged_in) act("login", () => api.googleLogin(), "구글 로그인 완료");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loaded]);

  if (!st || !dev || !profiles) return <div className="empty">불러오는 중…</div>;
  const android = dev.platform === "android";
  const checking = asking > 0 && st.logged_in && !st.drive && !st.drive_error;

  return (
    // .stack: every card 10px apart, as on the other settings tabs.
    <div className="stack">
      <div className="card">
        <div className="section-title">저장 상태</div>
        <div className="tbl-wrap">
        <table className="sync-table">
          <thead>
            <tr><th>구분</th><th>저장 시각</th><th>담긴 내용의 시각</th></tr>
          </thead>
          <tbody>
            <tr>
              <td><b>자동 저장</b><div className="faint small">현재 화면에 보이는 내용</div></td>
              <td><When>{fmtTs(st.auto_saved_at)}</When></td>
              <td><When>{fmtTs(st.auto_saved_at)}</When></td>
            </tr>
            <tr>
              <td><b>수동 저장</b><div className="faint small">이 기기에 직접 저장한 DB</div></td>
              <td><When>{fmtTs(st.manual_saved_at)}</When></td>
              <td><When>{st.manual_saved_at ? fmtTs(st.manual_local_modified) : "없음"}</When><div className="sync-same"><Same a={st.manual_saved_at ? st.manual_local_modified : null} b={st.auto_saved_at} /></div></td>
            </tr>
            <tr>
              <td><b>구글 드라이브</b><div className="faint small">{st.drive?.device ? `${st.drive.device === "android" ? "폰" : "PC"}에서 올림` : "백업 파일"}</div></td>
              <td><When>{!st.logged_in ? "로그인 필요" : checking ? "확인 중…" : st.drive_error ? <span style={{ color: "var(--danger)" }}>확인 실패</span> : st.drive?.modified_time ? fmtTs(new Date(st.drive.modified_time).getTime()) : "없음"}</When></td>
              <td><When>{st.drive ? fmtTs(st.drive.local_modified) : checking ? "확인 중…" : "없음"}</When><div className="sync-same"><Same a={st.drive?.local_modified} b={st.auto_saved_at} /></div></td>
            </tr>
          </tbody>
        </table>
        </div>
        {/* One line, always there: every edit and backup changes it, and the buttons below stay put.
            A long Drive error is cut; a press shows all of it (a tooltip never shows on touch). */}
        <div className="small muted" style={{ minHeight: "1.55em", marginTop: 6 }}>
          {st.drive_error ? (
            <button type="button" className="row-btn ellipsis" style={{ color: "var(--danger)" }} title="전체 내용 보기" onClick={() => toast(st.drive_error ?? "", "error")}>{st.unsynced ? "백업하지 않은 변경 있음 · " : ""}{st.drive_error}</button>
          ) : (
            <div className="ellipsis">{!st.logged_in ? "" : st.unsynced ? "드라이브에 아직 올리지 않은 변경이 있습니다" : "드라이브에 올리지 않은 변경이 없습니다"}</div>
          )}
        </div>
        <div className="row" style={{ marginTop: 10 }}>
          <button className="btn sm" onClick={() => load(true)}><Icon svg={refreshIcon} /> 새로고침</button>
        </div>
      </div>

      <div className="grid2 section">
        <div className="card">
          <div className="section-title">저장</div>
          <div className="btn-group">
            <button className="btn" title="이 기기에 따로 한 벌 저장합니다" disabled={!!busy} onClick={() => act("manual", () => api.manualSave(), "현재 내용을 수동 저장했습니다")}><Icon svg={saveIcon} /> 수동 저장</button>
            <button className="btn primary" disabled={!!busy || !st.logged_in} onClick={() => act("drive-up", async () => { const o = await api.driveBackup(); if (o.kind !== "needs_choice") toast(describe(o), "ok"); }, "")}><Icon svg={cloudUploadIcon} /> <SteadyText sizes={["백업 중…", "드라이브에 백업"]}>{busy === "drive-up" ? "백업 중…" : "드라이브에 백업"}</SteadyText></button>
            <button className="btn" disabled={!!busy || !st.logged_in} onClick={() => act("drive-sync", async () => { const o = await api.syncNow(); if (o.kind !== "needs_choice") toast(describe(o), "ok"); }, "")}><Icon svg={syncIcon} /> <SteadyText sizes={["동기화 중…", "지금 동기화"]}>{busy === "drive-sync" ? "동기화 중…" : "지금 동기화"}</SteadyText></button>
          </div>
          <div className="faint small" style={{ marginTop: 10 }}>
            드라이브에도 다른 기기의 새 변경이 있으면 덮어쓰지 않고 양쪽을 합친 뒤 올립니다. 같은 항목이 양쪽에서 다르게 바뀐 경우에만 어느 쪽을 우선할지 묻습니다. 양쪽에서 고친 일정은 묻지 않고 나중에 고친 쪽을 씁니다.
          </div>
        </div>
        <div className="card">
          <div className="section-title">불러오기 (현재 내용 덮어쓰기)</div>
          <div className="btn-group">
            <button className="btn" disabled={!!busy || !st.manual_saved_at} onClick={async () => (await confirmDialog(`수동 저장본(${fmtTs(st.manual_saved_at)})으로 현재 내용을 덮어씁니다.\n지금 화면의 내용은 사라집니다. 계속할까요?`, true)) && act("load-manual", () => api.loadManual(), "")}>수동 저장본 불러오기</button>
            <button className="btn" disabled={!!busy || !st.drive} onClick={async () => (await confirmDialog(`드라이브 백업(${fmtTs(st.drive?.local_modified)} 내용)으로 현재 내용을 덮어씁니다.\n지금 화면의 내용은 사라집니다. 계속할까요?`, true)) && act("drive-down", () => api.driveLoad(), "")}><SteadyText sizes={["불러오는 중…", "드라이브 백업 불러오기"]}>{busy === "drive-down" ? "불러오는 중…" : "드라이브 백업 불러오기"}</SteadyText></button>
          </div>
          <div className="faint small" style={{ marginTop: 10 }}>덮어쓰기 직전 내용은 데이터 폴더의 <code>live.db.before-load</code>에 한 벌 남겨 둡니다.</div>
        </div>
      </div>

      <FileSyncCard loggedIn={st.logged_in} />

      <div className={`card section ${st.logged_in ? "" : "is-disabled"}`} aria-disabled={!st.logged_in}>
        <div className="section-title">자동 백업·로드 {!st.logged_in && <span className="badge">구글 로그인 후 사용 가능</span>}</div>
        <label className="row nowrap check-line" style={{ marginBottom: 8 }}>
          <input type="checkbox" disabled={!st.logged_in || !!busy} checked={st.logged_in && st.auto_backup} onChange={(e) => act("auto", () => api.setAuto(e.target.checked, st.auto_load), "")} />
          <span><b>자동 백업</b> — {android ? "앱이 백그라운드로 갈 때(뒤로 가기·홈 버튼)" : "창의 X 버튼으로 닫을 때"} 바뀐 내용이 있으면 드라이브에 올립니다</span>
        </label>
        <label className="row nowrap check-line">
          <input type="checkbox" disabled={!st.logged_in || !!busy} checked={st.logged_in && st.auto_load} onChange={(e) => act("auto", () => api.setAuto(st.auto_backup, e.target.checked), "")} />
          <span><b>자동 로드</b> — {android ? "앱을 켤 때와 다시 돌아올 때" : "프로그램을 켤 때"} 드라이브의 최신 내용을 가져옵니다</span>
        </label>
        <div className="notice" style={{ marginTop: 10 }}>
          각 DB의 마지막 저장 시각으로 어느 쪽이 바뀌었는지 판단합니다. 한쪽만 바뀌었으면 그쪽 내용으로 맞추고, 양쪽 다 바뀌었으면 git처럼 합칩니다.
          같은 항목이 양쪽에서 다르게 바뀐 경우에만 <b>로컬 DB</b>와 <b>구글 드라이브</b> 중 우선할 쪽을 고르는 창이 뜹니다.
          양쪽에서 고친 일정은 묻지 않고 나중에 고친 쪽을 씁니다. 한쪽에서 지우고 다른 쪽에서 고친 일정은 묻습니다.
          창을 닫을 때·백그라운드로 갈 때는 묻지 않고 건너뛰며, 다음에 켤 때 묻습니다.
        </div>
      </div>

      <ProfilesCard list={profiles} reload={loadProfiles} />

      <div className="card section" id="google">
        {/* One line whatever it says (a long address is cut), so 로그인 / 로그아웃 below stays put. */}
        <div className="section-title">
          <span className="nowrap">구글 연동</span>
          {st.email && (
            <span className="row nowrap" style={{ minWidth: 0, gap: 0 }}>
              <span className={`badge ellipsis ${st.logged_in ? "ok" : ""}`} title={st.email}>{st.email}</span>
              {!st.logged_in && <span className="badge warn nowrap" style={{ flexShrink: 0 }}>다시 로그인 필요</span>}
            </span>
          )}
        </div>
        {!android && !dev.google.env_client && (
          <p className="notice" style={{ marginTop: 0 }}>이 빌드에는 구글 클라이언트 정보가 들어 있지 않아 로그인할 수 없습니다. 프로젝트 루트 <code>.env</code>를 채운 뒤 다시 빌드하세요.</p>
        )}
        <p className="muted small" style={{ marginTop: 0 }}>구글 계정으로 로그인하면 드라이브 백업·동기화와 구글 캘린더 연동을 쓸 수 있습니다. {android ? "PC와" : "폰과"} 같은 계정으로 로그인해야 같은 백업을 봅니다.</p>
        <div className="row" style={{ marginTop: 10 }}>
          {!st.logged_in && (
            <button className="btn primary" disabled={!!busy || (!android && !dev.google.env_client)} onClick={() => act("login", () => api.googleLogin(), "구글 로그인 완료")}>구글 로그인</button>
          )}
          {/* Also after the login expired: the way to change to another account. */}
          {(st.logged_in || st.email) && (
            <button className="btn" disabled={busy === "login"} onClick={async () => (await confirmDialog("구글 로그아웃할까요? 자동 백업·로드도 꺼집니다.")) && act("logout", () => api.googleLogout(), "로그아웃했습니다")}>로그아웃</button>
          )}
          {/* Takes only the room left in the line, so it never moves what is below. */}
          {busy === "login" && <span className="small muted ellipsis" style={{ flex: "1 1 0", minWidth: 0 }}>브라우저에서 로그인하세요…</span>}
        </div>
      </div>
      <div className="faint small section">데이터 폴더: <code>{dev.data_dir}</code></div>
    </div>
  );
}
