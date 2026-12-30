import { useEffect, useState } from "react";
import { useTauriEvent } from "../../lib/events";
import { api, onChange } from "../../lib/api";
import { useUnsaved } from "../../lib/unsaved";
import { fmtSize } from "../../components/Attachments";
import { run, SteadyText, toast } from "../../components/ui";
import { Icon } from "../../components/Icon";
import folderIcon from "@material-symbols/svg-400/rounded/folder.svg?raw";

// The 첨부 파일 동기화 (attachment file sync) card of the 백업·동기화 tab:
// the size limit for files synced to Google Drive, counts of files by sync
// state, and a "sync files now" button with live progress from Rust
// ("files-progress" / "files-synced" events). Shown by: SyncSection.

/** What api.attSummary returns (the type is taken from the function itself). */
type Summary = Awaited<ReturnType<typeof api.attSummary>>;

/**
 * Size limit for syncing attached files + a manual "sync files now".
 * `loggedIn`: whether this profile is signed in to Google (needed to sync).
 */
export default function FileSyncCard({ loggedIn }: { loggedIn: boolean }) {
  const [sum, setSum] = useState<Summary | null>(null);
  // The limit being typed; null = nothing typed, the box shows the stored one.
  const [typed, setTyped] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<string | null>(null);

  // Re-read the counts and the stored limit.
  const load = () => api.attSummary().then(setSum).catch((e) => toast(String(e), "error"));
  // Reload when attachments change; show progress while files sync (manual or
  // the automatic run after a DB sync). The returned function unsubscribes.
  useEffect(() => {
    load();
    const off1 = onChange((t) => (t === "attachments" || t === "*") && load());
    return () => off1();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useTauriEvent<{ stage: string; name: string; done: number; total: number }>("files-progress", (p) =>
    // The count first: a long file name is cut at the end of the line.
    setProgress(`${p.stage === "upload" ? "올리는 중" : "받는 중"} (${p.done + 1}/${p.total}): ${p.name}`),
  );
  useTauriEvent("files-synced", () => { setProgress(null); load(); });

  // null: nothing to save. An emptied box is not 0, a limit that would take every file off Drive.
  const limit = !sum || typed === null || typed.trim() === "" || !Number.isFinite(Number(typed)) || Number(typed) === sum.limit_mb ? null : Number(typed);
  useUnsaved(limit !== null);
  const saveLimit = async () => {
    if (limit === null || limit < 0) return;
    const ok = await run(async () => { await api.attSetLimit(limit); return true; }, `${limit}MB 이하 파일을 동기화합니다`);
    await load();
    if (ok) setTyped((t) => (t === typed ? null : t));
  };

  return (
    <div className="card section">
      <div className="section-title">첨부 파일 동기화</div>
      <div className="row" style={{ marginBottom: 8 }}>
        <span>이 크기 이하 파일만 드라이브에 동기화</span>
        <input type="number" min={0} step={1} value={typed ?? (sum ? String(sum.limit_mb) : "")} onChange={(e) => setTyped(e.target.value)} onBlur={() => typed?.trim() === "" && setTyped(null)} style={{ width: 90 }} aria-label="동기화할 최대 파일 크기(MB)" />
        <span>MB</span>
        <button className="btn sm" onClick={saveLimit} disabled={limit === null || limit < 0}>적용</button>
      </div>
      <p className="faint small" style={{ marginTop: 0 }}>
        기본값은 이 기준을 따르고, 파일마다 <b>길게 누르기(우클릭)</b>로 "항상 동기화 / 동기화 안 함"을 따로 정할 수 있습니다.
        이 기준은 모든 기기에 함께 적용됩니다. 동기화하지 않는 파일은 다른 기기에서 이름과 "동기화되지 않음"만 보입니다.
      </p>
      {/* Drawn before the counts are read too ("–"), so the button below is in its place from the start. */}
      <div className="kv" style={{ marginBottom: 10 }}>
        <span>첨부 파일</span><span>{sum ? `${sum.files}개` : "–"}</span>
        <span>동기화 대상</span><span>{sum ? `${sum.synced}개 · ${fmtSize(sum.synced_bytes)}` : "–"}</span>
        <span>이 기기에만 보관</span><span>{sum ? `${sum.local_only}개` : "–"}</span>
        <span>이 기기에 없음</span><span>{sum ? `${sum.not_here}개` : "–"}</span>
      </div>
      <div className="row">
        <button className="btn" disabled={busy || !loggedIn} onClick={async () => { setBusy(true); const r = await run(() => api.filesSync()); setBusy(false); setProgress(null); if (r) toast(`파일 동기화: 올림 ${r.uploaded} · 받음 ${r.downloaded} · 드라이브에서 정리 ${r.removed_from_drive}${r.failed.length ? `
실패 ${r.failed.length}건 (다음 동기화 때 다시 시도): ${r.failed[0]}` : ""}`, r.failed.length ? "error" : "ok"); load(); }}>
          <Icon svg={folderIcon} /> <SteadyText sizes={["파일 동기화 중…", "파일 지금 동기화"]}>{busy ? "파일 동기화 중…" : "파일 지금 동기화"}</SteadyText>
        </button>
      </div>
      {/* One line, always there: every file has another name length, and the text below must not jump with it. */}
      <div className="small muted ellipsis" style={{ minHeight: "1.55em", marginTop: 6 }}>{progress}</div>
      <p className="faint small" style={{ marginTop: 4 }}>
        파일은 내용(해시)으로 구분해서, 드라이브와 이 기기 중 <b>없는 쪽에만</b> 올리거나 받습니다. 이미 있는 파일은 다시 전송하지 않습니다.
        DB 동기화가 끝나면 백그라운드에서 자동으로 진행됩니다.
      </p>
    </div>
  );
}
