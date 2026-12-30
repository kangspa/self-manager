// AudioWorklet "sm-tap": forwards mono Float32 frames to the main thread.
// Loaded by src/features/work/recorder.ts.
class Tap extends AudioWorkletProcessor {
  process(inputs) {
    const ch = inputs[0] && inputs[0][0];
    if (ch) this.port.postMessage(ch.slice(0));
    return true;
  }
}
registerProcessor("sm-tap", Tap);
