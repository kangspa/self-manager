import { useEffect, useState } from "react";
import { MeetingRecorder } from "./recorder";
import { api, notifyChange, waitedFor } from "../../lib/api";
import { addUnsaved } from "../../lib/unsaved";

// Recordings in progress, by AI note. They live here rather than in a
// component, so folding a note, scrolling it out of an editor, or opening
// another page never cuts a recording off; it ends only when stopped.
// It is a tiny observer pattern: module-level state plus a listener set that
// the hooks below subscribe to, so screens re-render on every change.
// Used by: AiNote (controls), RecordingPill (indicator on every page).

/** meeting (AI note) id -> its running recorder. */
const active = new Map<number, MeetingRecorder>();
// Recordings not in their note yet: running, being stored, or failed to be. Only
// stopRecording makes the audio the note's; closing before that loses all of it.
const unstored = new Set<number>();
addUnsaved(() => unstored.size > 0, "저장하지 않은 녹음이 있습니다. 녹음 중이면 먼저 '종료'를 눌러야 저장됩니다.");
// Audio files being read into a note.
let importing = 0;
addUnsaved(() => importing > 0, "오디오 파일을 가져오는 중입니다.");
const listeners = new Set<() => void>();
/** Tell every subscribed screen to re-render (also called by the recorder each second). */
const tick = () => listeners.forEach((f) => f());

/** Start recording into the AI note `meetingId` (no-op if already recording). Throws if the mic or Rust refuses. */
export async function startRecording(meetingId: number) {
  if (active.has(meetingId)) return;
  const r = new MeetingRecorder(meetingId, tick);
  await r.start();
  active.set(meetingId, r);
  unstored.add(meetingId);
  notifyChange("meetings");
  tick();
}

/**
 * Stop and save the recording: removed from `active` first so the UI shows it
 * stopped at once, then the last audio is sent and Rust closes the file. The
 * note and its attachments (the audio file) are refreshed even on failure.
 */
export async function stopRecording(meetingId: number) {
  const r = active.get(meetingId);
  if (!r) return;
  active.delete(meetingId);
  tick();
  try {
    // Waited for: a close right after 종료 lets it finish.
    await waitedFor(r.stop());
    unstored.delete(meetingId);
  } finally {
    notifyChange("meetings");
    notifyChange("attachments");
    tick();
  }
}

/** Brings back the note's recording that was cut off (or could not be stored): nothing of it is left to store then. */
export async function recoverRecording(meetingId: number) {
  await api.recRecover(meetingId);
  unstored.delete(meetingId);
}

/** Deletes that recording instead of bringing it back. */
export async function discardRecording(meetingId: number) {
  await api.recDiscard(meetingId);
  unstored.delete(meetingId);
}

/** Reads the audio file at `path` into the AI note. */
export async function importAudio(meetingId: number, path: string) {
  importing++;
  try {
    return await api.meetingImport(meetingId, path);
  } finally {
    importing--;
  }
}

/** Deletes the AI note with its audio (so nothing of it is left to store). */
export async function deleteNote(meetingId: number) {
  await api.meetingDelete(meetingId);
  unstored.delete(meetingId);
}

/** Pause (true) or resume (false); audio taken while paused is dropped. Resuming may fail (no microphone): it says so and stays paused. */
export function pauseRecording(meetingId: number, paused: boolean) {
  void active.get(meetingId)?.pause(paused);
}

/** Subscribe the calling component to `tick`, so it re-renders on every recording change. */
function useTick() {
  const [, force] = useState(0);
  useEffect(() => {
    const f = () => force((x) => x + 1);
    listeners.add(f);
    return () => {
      listeners.delete(f);
    };
  }, []);
}

/** The note's recording in progress (re-rendering every second), or undefined. */
export function useRecording(meetingId: number) {
  useTick();
  return active.get(meetingId);
}

/** Every recording in progress, for the indicator shown on all pages. */
export function useRecordings() {
  useTick();
  return [...active.entries()].map(([id, r]) => ({ id, seconds: r.seconds, paused: r.paused }));
}

/** Seconds as a clock: "mm:ss", or "h:mm:ss" from one hour. Used by: AiNote, RecordingPill. */
export const fmtClock = (s: number) => {
  const t = Math.floor(s);
  const h = Math.floor(t / 3600);
  const mm = String(Math.floor(t / 60) % 60).padStart(2, "0");
  const ss = String(t % 60).padStart(2, "0");
  return h ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
};
