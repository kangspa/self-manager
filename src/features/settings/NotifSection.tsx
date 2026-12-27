import { useEffect, useRef, useState } from "react";
import { api, db } from "../../lib/api";
import { useRows } from "../../lib/hooks";
import { isAndroid } from "../../lib/platform";
import { Empty, SearchBox, toast } from "../../components/ui";
import { useLedgerOptions } from "../ledger/ledgerShared";
import { AppIcon, RuleLinks } from "../ledger/RuleLinks";

// The 알림 가계부 (notification ledger) settings tab. On the phone: pick which
// apps (bank, card, payment) have their notifications read; Rust keeps the
// withdrawal ("출금") alerts as ledger inbox entries (`notif_inbox`),
// confirmed in the ledger's 알림함 (inbox). Everywhere (the PC too): the
// 규칙 연결 of each app read (ledger/RuleLinks: the 결제 위치 / 품목 / 상태
// an expense from it starts with).
// `api.native(...)` calls the Android plugin (app list, notification access).
// Shown by: Settings.

/** An app installed on the phone (from the Android plugin); `icon` is an image URL. */
type App = { package: string; label: string; icon?: string };

/** The tab: on the phone the app checklist (PhoneApps); on the PC only the 규칙 연결 of the apps the phone reads. */
export default function NotifSection() {
  if (isAndroid) return <PhoneApps />;
  return (
    <div className="stack">
      <p className="muted" style={{ margin: 0 }}>
        알림은 휴대폰에서 읽습니다. '출금'으로 시작하는 알림만 확인 필요에 들어갑니다. 휴대폰에서 고른 앱마다 그 지출에 처음부터 채울 <b>결제 위치·품목·현재 상태</b>를 여기서도 고칠 수 있으며, 동기화되면 휴대폰에도 반영됩니다.
      </p>
      <div className="card section">
        <div className="section-title">규칙 연결</div>
        <RuleLinks />
      </div>
    </div>
  );
}

/**
 * Android only. The phone's apps as a checklist: ticking one starts reading
 * its notifications, with a payment place named after it; unticking stops
 * (its rules are kept for next time). Top: every installed app, searchable,
 * with apps that posted notifications lately first; below: the apps being
 * read, with their 규칙 연결. In this order, since each tick adds or removes a
 * rules row: above the list it would move the checkbox just pressed.
 */
function PhoneApps() {
  const apps = useRows("notif_apps", { order: [["label", "asc"]] });
  const locs = useLedgerOptions().loc;
  const [installed, setInstalled] = useState<App[] | null>(null);
  const [filter, setFilter] = useState("");
  // Whether Android granted notification access (null = not known yet).
  const [access, setAccess] = useState<boolean | null>(null);
  // It was missing on this visit: the notice then stays (with another text) once granted.
  const wasOff = useRef(false);
  if (access === false) wasOff.current = true;
  // The package being switched on/off (its checkbox is disabled meanwhile).
  const [busy, setBusy] = useState<string | null>(null);

  const checkAccess = () => api.native<{ granted: boolean }>("notificationAccess").then((r) => setAccess(r.granted)).catch(() => setAccess((a) => a ?? true)); // cannot tell: no notice, but the cards wait for an answer
  useEffect(() => {
    checkAccess();
    // Back from the system's permission screen.
    const h = () => document.visibilityState === "visible" && checkAccess();
    document.addEventListener("visibilitychange", h);
    Promise.all([api.native<{ apps: App[] }>("listApps"), api.native<{ apps: App[] }>("recentPackages").catch(() => ({ apps: [] as App[] }))])
      .then(([list, recent]) => {
        // Apps that posted notifications lately come first: likely card / bank apps.
        const icons = new Map(list.apps.map((a) => [a.package, a.icon]));
        // Only apps that can be opened (the system UI and this app also post notifications).
        const recentApps = recent.apps.filter((a) => icons.has(a.package)).map((a) => ({ ...a, icon: icons.get(a.package) }));
        setInstalled([...recentApps, ...list.apps.filter((a) => !recentApps.some((r) => r.package === a.package))]);
      })
      .catch((e) => {
        toast(String(e), "error");
        setInstalled([]);
      });
    return () => document.removeEventListener("visibilitychange", h);
  }, []);

  const rowOf = (pkg: string) => apps.rows.find((x) => x.package === pkg);
  // Start/stop reading an app. The first time, its notif_apps row is created
  // (with an empty rule). Then api.notifSync hands the new watched-app list to
  // the Android listener and imports what it has queued.
  const toggle = async (a: App, on: boolean) => {
    setBusy(a.package);
    try {
      const row = rowOf(a.package);
      if (row) {
        await db.upsert("notif_apps", { id: row.id, enabled: on ? 1 : 0 });
      } else if (on) {
        // 결제 위치 follows the app: reuse a place with the same name or create one.
        let loc = locs.find((l) => l.label === a.label);
        if (!loc) loc = (await db.upsert("option_items", { set_key: "expense.location", label: a.label, color: "#4b8bf5", sort: locs.length })) as any;
        await db.upsert("notif_apps", { package: a.package, label: a.label, location_id: loc!.id, enabled: 1, rule_json: "{}" });
      }
      await api.notifSync();
    } catch (e) {
      toast(String(e), "error");
    }
    setBusy(null);
  };

  const on = apps.rows.filter((a) => a.enabled);
  const q = filter.trim().toLowerCase();
  const shown = (installed ?? []).filter((a) => !q || a.label.toLowerCase().includes(q) || a.package.toLowerCase().includes(q));
  const icon = (pkg: string) => installed?.find((a) => a.package === pkg)?.icon;

  const intro = (
    <p className="muted" style={{ margin: 0 }}>
      알림을 읽을 앱을 고르면 그 앱의 결제 알림에서 <b>지출명·결제 위치·구매 금액·구매 날짜</b>를 읽어 가계부 <b>알림함</b>에 모아 둡니다. 알림함에서 값을 확인·수정한 뒤 지출로 등록하며, PC와 동기화됩니다.
    </p>
  );
  // The cards wait for the first answer: the notice would else come in above them.
  if (access === null) return <div className="stack">{intro}</div>;

  return (
    <div className="stack">
      {intro}
      {wasOff.current && (
        // Both texts in one grid cell, so the box keeps its size when the permission is granted.
        <div className="notice" style={{ display: "grid", alignItems: "center" }}>
          <div className="row" style={{ gridArea: "1 / 1", visibility: access ? "hidden" : undefined }}>
            <b style={{ color: "var(--danger)" }}>알림 접근 권한이 필요합니다.</b>
            <button className="btn sm primary" onClick={() => api.native("openNotificationSettings")}>권한 설정 열기</button>
            <span className="faint small">설정에서 Self Manager를 켠 뒤 돌아오세요.</span>
          </div>
          {access && <b style={{ gridArea: "1 / 1" }}>알림 접근 권한이 켜져 있습니다.</b>}
        </div>
      )}
      <div className="card section">
        <div className="section-title">이 휴대폰의 앱</div>
        <SearchBox value={filter} onChange={setFilter} placeholder="앱 이름 검색" className="search-full" />
        {/* The box has its height before the list arrives too (.app-pick). */}
        <div className="list app-pick">
          {installed === null && <div className="faint small" style={{ padding: "9px 4px" }}>앱 목록을 읽는 중…</div>}
          {shown.map((a) => {
            const checked = !!rowOf(a.package)?.enabled;
            return (
              <label key={a.package} className="list-row click">
                <input type="checkbox" checked={checked} disabled={busy === a.package} onChange={(e) => toggle(a, e.target.checked)} />
                <AppIcon src={a.icon} />
                <div className="grow" style={{ minWidth: 0 }}>
                  <div className="ellipsis">{a.label}</div>
                  <div className="faint small ellipsis">{a.package}</div>
                </div>
              </label>
            );
          })}
          {installed !== null && shown.length === 0 && <Empty>찾는 앱이 없습니다</Empty>}
        </div>
      </div>
      <div className="card section">
        <div className="section-title">알림을 읽는 앱 · 규칙 연결 <span className="faint small">{on.length}개</span></div>
        {on.length === 0 ? (
          <div className="faint small">{!apps.loading && "아직 없습니다. 위 목록에서 카드사·은행·결제 앱을 체크하세요."}</div>
        ) : (
          <RuleLinks icon={icon} busy={busy} onStop={(a) => toggle({ package: a.package, label: a.label }, false)} />
        )}
      </div>
    </div>
  );
}
