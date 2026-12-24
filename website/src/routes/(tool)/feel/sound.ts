// The sounds, synthesized: the CSP has no media-src.

/** A burst of filtered noise, or a tone if it has a `shape`. Its pitch goes from `from` to `to`, in Hz. */
interface Strike {
  /** When it starts, in seconds. */
  readonly after?: number;
  readonly from: number;
  readonly length: number;
  readonly level: number;
  readonly shape?: OscillatorType;
  readonly to: number;
}

const DROP = [
  { from: 900, length: 0.07, level: 0.3, to: 260 },
  { from: 130, length: 0.06, level: 0.24, shape: "sine", to: 80 },
] as const;

export const VOICES = {
  back: [{ from: 1300, length: 0.07, level: 0.18, to: 2500 }],
  copy: [
    { from: 3000, length: 0.02, level: 0.16, to: 2400 },
    { after: 0.05, from: 3000, length: 0.02, level: 0.16, to: 2400 },
  ],
  cut: [
    { from: 5200, length: 0.03, level: 0.22, to: 7400 },
    { after: 0.07, from: 6000, length: 0.045, level: 0.3, to: 3600 },
  ],
  delete: [{ from: 2400, length: 0.16, level: 0.2, to: 320 }],
  done: [
    { from: 784, length: 0.12, level: 0.16, shape: "triangle", to: 784 },
    { after: 0.09, from: 1175, length: 0.22, level: 0.16, shape: "triangle", to: 1175 },
  ],
  down: [
    { from: 2300, length: 0.018, level: 0.26, to: 1500 },
    { from: 190, length: 0.045, level: 0.34, shape: "sine", to: 110 },
  ],
  drop: DROP,
  error: [
    { from: 233, length: 0.12, level: 0.2, shape: "triangle", to: 220 },
    { after: 0.13, from: 175, length: 0.2, level: 0.2, shape: "triangle", to: 165 },
  ],
  land: DROP,
  staple: [
    { from: 1500, length: 0.02, level: 0.34, to: 900 },
    { from: 150, length: 0.06, level: 0.4, shape: "sine", to: 90 },
    { after: 0.05, from: 4200, length: 0.025, level: 0.18, to: 3000 },
  ],
  tick: [{ from: 4400, length: 0.008, level: 0.16, to: 3800 }],
  turn: [{ from: 1700, length: 0.09, level: 0.2, to: 3100 }],
  unlock: [
    { from: 2600, length: 0.02, level: 0.24, to: 1900 },
    { after: 0.06, from: 420, length: 0.08, level: 0.2, shape: "triangle", to: 620 },
  ],
  up: [{ from: 3700, length: 0.012, level: 0.14, to: 3000 }],
} as const satisfies Record<string, readonly Strike[]>;

export type Voice = keyof typeof VOICES;

const VOLUME = 0.5;
const ATTACK = 0.001;
/** What an exponential fade ends at, as it cannot reach 0. */
const SILENCE = 0.0001;
/** The share by which the pitch of a strike varies, so that keys do not sound like a machine gun. */
const SPREAD = 0.06;

let output: { readonly context: AudioContext; readonly noise: AudioBuffer; readonly volume: GainNode } | undefined;

function open(): NonNullable<typeof output> {
  const context = new AudioContext({ latencyHint: "interactive" });
  const volume = new GainNode(context, { gain: VOLUME });
  volume.connect(context.destination);
  const noise = context.createBuffer(1, context.sampleRate / 2, context.sampleRate);
  const samples = noise.getChannelData(0);
  for (let index = 0; index < samples.length; index += 1) {
    samples[index] = Math.random() * 2 - 1;
  }
  return { context, noise, volume };
}

/** Plays `voice`; silent before the user's first gesture, when browsers refuse and warn. */
export function play(voice: Voice): void {
  if (!navigator.userActivation.hasBeenActive) {
    return;
  }
  output ??= open();
  const { context, noise, volume } = output;
  if (context.state === "suspended") {
    context.resume().catch(() => undefined);
  }
  const strikes: readonly Strike[] = VOICES[voice];
  for (const { after = 0, from, length, level, shape, to } of strikes) {
    const start = context.currentTime + after;
    const end = start + length;
    const pitch = 1 + (Math.random() - 0.5) * SPREAD;
    const gain = new GainNode(context, { gain: 0 });
    gain.gain.setValueAtTime(0, start);
    gain.gain.linearRampToValueAtTime(level, start + ATTACK);
    gain.gain.exponentialRampToValueAtTime(SILENCE, end);
    gain.connect(volume);
    const tuned =
      shape === undefined
        ? new BiquadFilterNode(context, { Q: 0.9, type: "bandpass" })
        : new OscillatorNode(context, { type: shape });
    tuned.frequency.setValueAtTime(from * pitch, start);
    tuned.frequency.exponentialRampToValueAtTime(to * pitch, end);
    tuned.connect(gain);
    if (tuned instanceof OscillatorNode) {
      tuned.start(start);
      tuned.stop(end);
    } else {
      const burst = new AudioBufferSourceNode(context, { buffer: noise });
      burst.connect(tuned);
      burst.start(start, Math.random() * (noise.duration - length), length);
    }
  }
}
