import { api } from "../../lib/api";
import { notStored, writeStarted } from "../../lib/failedWrites";
import { toast } from "../../components/ui";

// Microphone capture for AI notes (meeting recordings). Flow:
//   getUserMedia (mic) -> AudioContext at 16 kHz -> AudioWorklet "sm-tap"
//   -> Float32 frames to `push` -> about 1 s buffered -> `flush` converts to
//   16-bit PCM -> api.recAppend sends it to Rust, which writes the audio file.
// Rust commands: recStart (open, returns a token), recAppend, recStop.
// Used by: recordings.ts (which keeps recorders alive across pages).

// AudioWorklet that forwards mono Float32 frames to the main thread.
// (An AudioWorklet is a small script the browser runs on its audio thread;
// it is loaded from this string through a temporary blob: URL in `start`.)
const WORKLET = `
class Tap extends AudioWorkletProcessor {
  process(inputs) {
    const ch = inputs[0] && inputs[0][0];
    if (ch) this.port.postMessage(ch.slice(0));
    return true;
  }
}
registerProcessor("sm-tap", Tap);
`;

/**
 * Records the microphone as 16 kHz mono PCM and streams it to Rust once per
 * second, so a long meeting never sits in webview memory and a crash loses at
 * most a second of audio.
 */
export class MeetingRecorder {
  private ctx?: AudioContext;
  private stream?: MediaStream;
  private node?: AudioWorkletNode;
  private buf: Float32Array[] = [];
  private bufLen = 0;
  private wake?: { release: () => Promise<void> };
  // The chain of chunk uploads; each new chunk waits for the previous one.
  private sending = Promise.resolve();
  private told = false;
  /** Seconds of audio recorded so far (pauses excluded). */
  seconds = 0;
  /** Smoothed input loudness 0..1 (kept for a level meter; no screen reads it at present). */
  level = 0;
  paused = false;

  // Handed out when the recording opens; every chunk carries it (see stt::Recorder).
  private token = "";
  // `private meetingId` in the parameter list also declares and sets the field.
  // `onTick` is called after each chunk and on pause, so screens can update.
  constructor(private meetingId: number, private onTick: () => void) {}

  /** Ask for the mic, open the recording in Rust, and start capturing. Throws (after cleaning up) on failure. */
  async start() {
    this.stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
    // Open the recording (and get its token) before any audio is taken: a
    // chunk sent earlier would carry no token and be refused, losing audio.
    try {
      this.token = await api.recStart(this.meetingId);
    } catch (e) {
      this.stream.getTracks().forEach((t) => t.stop());
      throw e;
    }
    try {
      // Asking for 16 kHz makes the browser resample for us (what whisper expects).
      this.ctx = new AudioContext({ sampleRate: 16000 });
      const url = URL.createObjectURL(new Blob([WORKLET], { type: "application/javascript" }));
      await this.ctx.audioWorklet.addModule(url);
      URL.revokeObjectURL(url);
      const src = this.ctx.createMediaStreamSource(this.stream);
      this.node = new AudioWorkletNode(this.ctx, "sm-tap");
      this.node.port.onmessage = (e) => this.push(e.data as Float32Array);
      src.connect(this.node);
    } catch (e) {
      // Close the recording opened above, or it would stay open (and block switching accounts).
      this.stream.getTracks().forEach((t) => t.stop());
      await this.ctx?.close().catch(() => undefined);
      await api.recStop(this.meetingId).catch(() => undefined);
      throw e;
    }
    try {
      // Keeps the phone screen on; Android may suspend the webview otherwise.
      this.wake = await (navigator as any).wakeLock?.request("screen");
    } catch {
      /* wake lock not available */
    }
  }

  /** One frame from the worklet: buffer it, update `level`, send once a second has built up. */
  private push(frame: Float32Array) {
    if (this.paused || !this.ctx) return;
    this.buf.push(frame);
    this.bufLen += frame.length;
    let peak = 0;
    for (let i = 0; i < frame.length; i += 8) peak = Math.max(peak, Math.abs(frame[i]));
    this.level = this.level * 0.8 + peak * 0.2;
    if (this.bufLen >= this.ctx.sampleRate) this.flush();
  }

  /** Convert the buffered frames to 16-bit little-endian PCM (clamped to -1..1) and queue the upload. */
  private flush() {
    if (!this.bufLen) return;
    const pcm = new Int16Array(this.bufLen);
    let o = 0;
    for (const f of this.buf) {
      for (let i = 0; i < f.length; i++) pcm[o++] = Math.max(-1, Math.min(1, f[i])) * 0x7fff;
    }
    this.seconds += this.bufLen / (this.ctx?.sampleRate ?? 16000);
    this.buf = [];
    this.bufLen = 0;
    const bytes = new Uint8Array(pcm.buffer);
    // Keep chunks in order.
    this.sending = this.sending.then(() => api.recAppend(this.meetingId, this.token, bytes).then(() => undefined)).catch((e) => this.lost(e));
    this.onTick();
  }

  /** A piece of audio that could not be written: told once, and before the app closes (lib/failedWrites). */
  private lost(e: unknown) {
    console.error(e);
    if (!this.told) toast(`녹음의 일부를 저장하지 못했습니다: ${e}`, "error");
    this.told = true;
    notStored("recording", { id: this.meetingId, audio: 1 }, String(e), writeStarted());
  }

  /** Pause sends what is buffered; frames arriving while paused are dropped in `push`. */
  pause(p: boolean) {
    this.paused = p;
    if (p) this.flush();
    this.onTick();
  }

  /** Send the rest, release the mic and audio context, wait for every upload, then close the recording in Rust. */
  async stop() {
    this.flush();
    this.node?.disconnect();
    this.stream?.getTracks().forEach((t) => t.stop());
    await this.ctx?.close();
    await this.sending;
    try {
      await this.wake?.release();
    } catch {
      /* already released */
    }
    return api.recStop(this.meetingId);
  }
}
