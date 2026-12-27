// Turns the microphone into what dictation sends: 16 kHz, one channel, 16 bits, a tenth of a
// second at a time. It runs on the audio thread, and only while somebody dictates.

const RATE = 16000;
const PART = RATE / 10;

class Capture extends AudioWorkletProcessor {
  constructor() {
    super();
    // Samples of the microphone for each sample sent.
    this.step = sampleRate / RATE;
    this.next = this.step;
    this.seen = 0;
    this.sum = 0;
    this.count = 0;
    this.value = 0;
    this.part = new Int16Array(PART);
    this.at = 0;
    this.power = 0;
    this.done = false;
    // Any message asks for what is left. `null` then says that nothing else comes.
    this.port.onmessage = () => {
      if (this.done) return;
      this.done = true;
      this.send();
      this.port.postMessage(null);
    };
  }

  send() {
    if (this.at === 0) return;
    const sound = this.part.slice(0, this.at).buffer;
    const level = Math.sqrt(this.power / this.at);
    this.at = 0;
    this.power = 0;
    this.port.postMessage({ sound, level }, [sound]);
  }

  process(inputs) {
    if (this.done) return false;
    const channel = inputs[0][0];
    if (!channel) return true;
    for (const sample of channel) {
      this.sum += sample;
      this.count += 1;
      this.seen += 1;
      // More than once for a microphone slower than what is sent.
      while (this.seen >= this.next) {
        this.next += this.step;
        if (this.count > 0) this.value = Math.max(-1, Math.min(1, this.sum / this.count));
        this.sum = 0;
        this.count = 0;
        this.part[this.at] = this.value * 32767;
        this.at += 1;
        this.power += this.value * this.value;
        if (this.at === PART) this.send();
      }
    }
    return true;
  }
}

registerProcessor("dictation", Capture);
