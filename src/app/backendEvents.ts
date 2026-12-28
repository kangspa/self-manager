import { useEffect } from "react";
import { useTauriEvent } from "../lib/events";
import { api, isStaying, notifyChange } from "../lib/api";
import { blockInput, coverText, lossText, saveAll } from "../lib/profiles";
import { WriteError } from "../lib/failedWrites";
import { confirmDialog, toast } from "../components/ui";

// Closing the window: `uncover` removes the cover while one is up, `round`
// tells an answer that came too late (the window was opened again meanwhile).
let uncover: (() => void) | null = null;
let round = 0;
// The question below is open: a further X changes nothing, it still waits for its answer.
let asking = false;
function stopClosing() {
  round++;
  uncover?.();
  uncover = null;
}

/**
 * The window's X was pressed; Rust waits for the answer (and asks again while
 * there is none). Everything typed is stored first, under a cover, so nothing
 * can be typed after the last save. The cover stays until the window is gone.
 * Whatever is not stored is never dropped silently: the window stays, and only
 * the answer to a question closes it.
 */
async function saveBeforeClose() {
  if (uncover) return; // still saving
  if (asking) return void (await api.closeReady(false));
  const mine = ++round;
  uncover = blockInput("저장하는 중…");
  const saved = await saveAll().catch(() => false);
  if (mine !== round) return;
  const problem = lossText(saved);
  if (!problem) return api.closeReady(true);
  stopClosing();
  asking = true;
  const close = await api.closeReady(false).then(() => confirmDialog(`${problem}저장하지 않고 닫을까요?`, true)).finally(() => (asking = false));
  if (!close) return;
  uncover = blockInput("닫는 중…");
  await api.closeReady(true);
}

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
  useTauriEvent("save-before-close", () => void saveBeforeClose());
  // A write whose failure nobody handles (a name saved on leaving its box) is told here.
  useEffect(() => {
    const h = (e: PromiseRejectionEvent) => {
      if (e.reason instanceof WriteError) toast(String(e.reason), "error");
    };
    window.addEventListener("unhandledrejection", h);
    return () => window.removeEventListener("unhandledrejection", h);
  }, []);
  // Opened again before it had closed: usable again.
  useTauriEvent("close-cancelled", stopClosing);
  // The live DB content was replaced (manual / Drive load, merge): every view
  // re-reads its data in place instead of reloading the page, so whatever is
  // being typed stays (autosave drafts keep their edits and save them on top;
  // ids are unique across devices, and a save to a row deleted meanwhile is dropped).
  useTauriEvent<string>("db-replaced", (p) => {
    if (isStaying()) return;
    notifyChange("*");
    toast(p === "drive" ? "드라이브 DB를 불러왔습니다" : p === "merge" ? "이 기기와 드라이브의 변경을 합쳤습니다" : "수동 저장 DB를 불러왔습니다", "ok");
  });
  // Backend-side writes (meeting pipeline) don't pass through the JS change bus.
  useTauriEvent("meeting-updated", () => { notifyChange("meetings"); notifyChange("attachments"); });
  // Background file sync finished: refresh "동기화됨 / 받는 중" labels.
  useTauriEvent("files-synced", () => void (isStaying() || notifyChange("attachments")));
  useTauriEvent("switch-backup", () => toast("계정을 바꾸기 전에 지금 계정의 변경과 새 첨부 파일을 드라이브에 백업합니다…"));
  // A reset backs up one account after the other (lib/profiles resetApp).
  useTauriEvent<{ email: string; n: number; total: number }>("reset-progress", (p) => coverText(`${p.email} 백업 중… (${p.n}/${p.total})`));
  useTauriEvent<string>("sync-error", (p) => toast(p, "error"));
  // Notifications the phone collected were stored (app start, resume, "지금 가져오기").
  // Always refresh: `p` counts only the ones waiting in 확인 필요, ignored ones may have come in too.
  useTauriEvent<number>("notif-imported", (p) => {
    notifyChange("notif_inbox");
    if (p > 0) toast(`새 결제 알림 ${p}건이 알림함의 '확인 필요'에 들어왔습니다`, "ok");
  });
}
