import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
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
  useEffect(() => {
    // listen() resolves to its unsubscribe function; collected so the cleanup
    // below can unsubscribe all of them.
    const offs: Promise<() => void>[] = [];
    // The live DB content was replaced (manual / Drive load, merge): every view
    // re-reads its data in place instead of reloading the page, so whatever is
    // being typed stays (autosave drafts keep their edits and save them on top;
    // ids are unique across devices, and a save to a row deleted meanwhile is dropped).
    offs.push(listen<string>("db-replaced", (e) => {
      notifyChange("*");
      toast(e.payload === "drive" ? "드라이브 DB를 불러왔습니다" : e.payload === "merge" ? "이 기기와 드라이브의 변경을 합쳤습니다" : "수동 저장 DB를 불러왔습니다", "ok");
    }));
    // Backend-side writes (meeting pipeline) don't pass through the JS change bus.
    offs.push(listen("meeting-updated", () => { notifyChange("meetings"); notifyChange("attachments"); }));
    // Background file sync finished: refresh "동기화됨 / 받는 중" labels.
    offs.push(listen("files-synced", () => notifyChange("attachments")));
    offs.push(listen("switch-backup", () => toast("계정을 바꾸기 전에 지금 계정의 변경과 새 첨부 파일을 드라이브에 백업합니다…")));
    offs.push(listen<string>("sync-error", (e) => toast(e.payload, "error")));
    offs.push(listen<number>("notif-imported", (e) => e.payload > 0 && toast(`결제 알림 ${e.payload}건이 가계부 알림함에 들어왔습니다`, "ok")));
    return () => offs.forEach((p) => p.then((f) => f()));
  }, []);
}
