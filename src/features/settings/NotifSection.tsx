import { useEffect, useState } from "react";
import { api, db } from "../../lib/api";
import { useRows } from "../../lib/hooks";
import { isAndroid } from "../../lib/platform";
import { Empty, toast } from "../../components/ui";
import { useLedgerOptions } from "../ledger/ledgerShared";
import { AppIcon, RuleLinks } from "../ledger/RuleLinks";

// The 알림 가계부 (notification ledger) settings tab. On the phone: pick which
// apps (card, bank, payment) have their notifications read; Rust and the
// Android side parse each notification into a ledger inbox entry
// (`notif_inbox`), confirmed in the ledger's 알림함 (inbox). Everywhere (the
// PC too): the 규칙 연결 of each app read (ledger/RuleLinks: its parsing rule
// and the 결제 위치 / 품목 / 상태 an expense from it starts with).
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
        알림은 휴대폰에서 읽습니다. 휴대폰에서 고른 앱마다 <b>알림을 읽는 규칙</b>과 그 지출에 처음부터 채울 <b>결제 위치·품목·현재 상태</b>를 여기서도 보고 고칠 수 있으며, 동기화되면 휴대폰도 같은 규칙으로 읽습니다.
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
 * (its rules are kept for next time). Top: the apps being read, with their
 * 규칙 연결; below: every installed app, searchable, with apps that posted
 * notifications lately first.
 */
function PhoneApps() {
  const apps = useRows("notif_apps", { order: [["label", "asc"]] });
  const locs = useLedgerOptions().loc;
  const [installed, setInstalled] = useState<App[] | null>(null);
  const [filter, setFilter] = useState("");
  // Whether Android granted notification access (null = not known yet).
  const [access, setAccess] = useState<boolean | null>(null);
  // The package being switched on/off (its checkbox is disabled meanwhile).
  const [busy, setBusy] = useState<string | null>(null);

  const checkAccess = () => api.native<{ granted: boolean }>("notificationAccess").then((r) => setAccess(r.granted)).catch(() => {});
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

  return (
    <div className="stack">
      <p className="muted" style={{ margin: 0 }}>
        알림을 읽을 앱을 고르면 그 앱의 결제 알림에서 <b>지출명·결제 위치·구매 금액·구매 날짜</b>를 읽어 가계부 <b>알림함</b>에 모아 둡니다. 알림함에서 값을 확인·수정한 뒤 지출로 등록하며, PC와 동기화됩니다.
      </p>
      {access === false && (
        <div className="notice row">
          <b style={{ color: "var(--danger)" }}>알림 접근 권한이 필요합니다.</b>
          <button className="btn sm primary" onClick={() => api.native("openNotificationSettings")}>권한 설정 열기</button>
          <span className="faint small">설정에서 Self Manager를 켠 뒤 돌아오세요.</span>
        </div>
      )}
      <div className="card section">
        <div className="section-title">알림을 읽는 앱 · 규칙 연결 <span className="faint small">{on.length}개</span></div>
        {on.length === 0 ? (
          <div className="faint small">아직 없습니다. 아래 목록에서 카드사·은행·결제 앱을 체크하세요.</div>
        ) : (
          <RuleLinks icon={icon} busy={busy} onStop={(a) => toggle({ package: a.package, label: a.label }, false)} />
        )}
      </div>
      <div className="card section">
        <div className="section-title">이 휴대폰의 앱</div>
        <input placeholder="앱 이름 검색" value={filter} onChange={(e) => setFilter(e.target.value)} style={{ width: "100%", marginBottom: 8 }} />
        {installed === null ? (
          <div className="faint small">앱 목록을 읽는 중…</div>
        ) : (
          <div className="list app-pick">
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
            {shown.length === 0 && <Empty>찾는 앱이 없습니다</Empty>}
          </div>
        )}
      </div>
    </div>
  );
}
