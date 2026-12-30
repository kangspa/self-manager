import { api } from "../../lib/api";
import { notStored, writeStarted } from "../../lib/failedWrites";
import { toast } from "../../components/ui";

// Microphone capture for AI notes (meeting recordings). Flow:
//   getUserMedia (mic) -> AudioContext at 16 kHz -> AudioWorklet "sm-tap"
//   -> Float32 frames to `push` -> about 1 s buffered -> `flush` converts to
//   16-bit PCM -> api.recAppend sends it to Rust, which writes the audio file.
// Rust commands: recStart (open, returns a token), recAppend, recStop.
// Used by: recordings.ts (which keeps recorders alive across pages).

// The AudioWorklet that forwards mono Float32 frames to the main thread (a
// small script the browser runs on its audio thread). A file of its own, not a
// blob: URL, which the content security policy (tauri.conf.json) refuses.
const WORKLET = "/pcm-tap.js";

const MIC: MediaStreamConstraints = { audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } };

/**
 * Records the microphone as 16 kHz mono PCM and streams it to Rust once per
 * second, so a long meeting never sits in webview memory. After a crash all but
 * the last second is in a file on this device, which becomes the note's audio
 * only when the user brings it back (AiNote, '끊긴 녹음 되살리기').
 */
export class MeetingRecorder {
  private ctx?: AudioContext;
  private stream?: MediaStream;
  private src?: MediaStreamAudioSourceNode;
  private node?: AudioWorkletNode;
  // The microphone went away (unplugged, permission taken back): going on needs a new stream.
  private lostMic = false;
  private reconnecting = false;
  // Set by stop(): what ends from then on ends on purpose.
  private stopping = false;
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
    this.stream = await navigator.mediaDevices.getUserMedia(MIC);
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
      await this.ctx.audioWorklet.addModule(WORKLET);
      this.node = new AudioWorkletNode(this.ctx, "sm-tap");
      this.node.port.onmessage = (e) => this.push(e.data as Float32Array);
      this.connect(this.ctx, this.node, this.stream);
      this.ctx.onstatechange = () => this.keepRunning();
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

  /** Feeds `stream` to the worklet and watches for its microphone going away. */
  private connect(ctx: AudioContext, node: AudioWorkletNode, stream: MediaStream) {
    this.src?.disconnect();
    this.stream = stream;
    this.src = ctx.createMediaStreamSource(stream);
    this.src.connect(node);
    this.lostMic = false;
    for (const t of stream.getAudioTracks()) {
      t.onended = () => this.stream === stream && this.micLost();
      if (t.readyState === "ended") this.micLost(); // gone before anyone listened
    }
  }

  /** No sound arrives any more: pause (keeping what was recorded) and say so, instead of showing "녹음 중" over nothing. */
  private micLost() {
    if (this.stopping) return;
    this.lostMic = true;
    void this.pause(true);
    toast("마이크 연결이 끊겨 녹음을 일시정지했습니다. 다시 연결한 뒤 '계속'을 누르세요.", "error");
  }

  /** The system may suspend the audio (another app takes it): start it again, and report only when that fails. */
  private keepRunning() {
    const s = this.ctx?.state;
    if (this.stopping || this.paused || s === "running" || s === "closed") return;
    this.ctx?.resume().catch(() => this.micLost());
  }

  /** Asks for the microphone again after it was lost. False (still paused) when there is none, or the recording ended meanwhile. */
  private async reconnect(): Promise<boolean> {
    if (this.reconnecting || !this.ctx || !this.node) return false;
    this.reconnecting = true;
    try {
      const stream = await navigator.mediaDevices.getUserMedia(MIC);
      if (this.stopping) {
        stream.getTracks().forEach((t) => t.stop());
        return false;
      }
      this.stream?.getTracks().forEach((t) => t.stop());
      this.connect(this.ctx, this.node, stream);
      return !this.lostMic;
    } catch (e) {
      if (!this.stopping) toast(`마이크를 다시 연결할 수 없습니다: ${e}`, "error");
      return false;
    } finally {
      this.reconnecting = false;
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

  /**
   * Pause sends what is buffered; frames arriving while paused are dropped in
   * `push`. Going on after the microphone was lost takes a new one first, and
   * stays paused (saying why) without it.
   */
  async pause(p: boolean) {
    if (!p && this.lostMic && !(await this.reconnect())) return;
    this.paused = p;
    if (p) this.flush();
    else this.keepRunning();
    this.onTick();
  }

  /** Send the rest, release the mic and audio context, wait for every upload, then close the recording in Rust. */
  async stop() {
    this.stopping = true;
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
