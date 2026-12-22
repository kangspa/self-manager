import { useTauriEvent } from "../lib/events";
import { notifyChange } from "../lib/api";
import { toast } from "../components/ui";

/**
 * Messages the Rust side sends on its own (not as the answer to a call):
 * data replaced by a sync, background jobs finished, sync errors. Each one
 * refreshes the affected screens (notifyChange) and/or shows a toast.
 * Started once by: app/App.
 *
 * Each event name below is emitted by Rust (`app.emit("<name>", payload)` in
 * src-tauri/src); grep that name there to find who sends it.
 */
export function useBackendEvents() {
  // The live DB content was replaced (manual / Drive load, merge): every view
  // re-reads its data in place instead of reloading the page, so whatever is
  // being typed stays (autosave drafts keep their edits and save them on top;
  // ids are unique across devices, and a save to a row deleted meanwhile is dropped).
  useTauriEvent<string>("db-replaced", (p) => {
    notifyChange("*");
    toast(p === "drive" ? "드라이브 DB를 불러왔습니다" : p === "merge" ? "이 기기와 드라이브의 변경을 합쳤습니다" : "수동 저장 DB를 불러왔습니다", "ok");
  });
  // Backend-side writes (meeting pipeline) don't pass through the JS change bus.
  useTauriEvent("meeting-updated", () => { notifyChange("meetings"); notifyChange("attachments"); });
  // Background file sync finished: refresh "동기화됨 / 받는 중" labels.
  useTauriEvent("files-synced", () => notifyChange("attachments"));
  useTauriEvent("switch-backup", () => toast("계정을 바꾸기 전에 지금 계정의 변경과 새 첨부 파일을 드라이브에 백업합니다…"));
  useTauriEvent<string>("sync-error", (p) => toast(p, "error"));
  // Notifications the phone collected were stored (app start, resume, "지금 가져오기").
  // Always refresh: `p` counts only the ones waiting in 확인 필요, ignored ones may have come in too.
  useTauriEvent<number>("notif-imported", (p) => {
    notifyChange("notif_inbox");
    if (p > 0) toast(`새 결제 알림 ${p}건이 알림함의 '확인 필요'에 들어왔습니다`, "ok");
  });
}
