import { Schema } from "effect";

export const sliders = {
  wordShare: { label: "Words that get a move", min: 0.05, max: 1, step: 0.05 },
  moveMs: { label: "Time one move takes", min: 100, max: 900, step: 20 },
  handFromWordMs: { label: "Hand against the word", min: -400, max: 400, step: 20 },
  headFromHandMs: { label: "Head against the hand", min: -300, max: 300, step: 20 },
  stillBeforeMs: { label: "Still before a move", min: 0, max: 1000, step: 50 },
};

function dial({ min, max, step }: typeof sliders.wordShare) {
  return Schema.Finite.check(
    Schema.isBetween({ minimum: min, maximum: max }),
    Schema.makeFilter(n => Math.abs(n / step - Math.round(n / step)) < 1e-9 || `Use steps of ${step}`),
  );
}

export const Timing = Schema.Struct({
  format: Schema.Literal("rat-timing-1"),
  wordShare: dial(sliders.wordShare),
  moveMs: dial(sliders.moveMs),
  handFromWordMs: dial(sliders.handFromWordMs),
  headFromHandMs: dial(sliders.headFromHandMs),
  stillBeforeMs: dial(sliders.stillBeforeMs),
});
export type Timing = typeof Timing.Type;
export const robot: Timing = {
  format: "rat-timing-1", wordShare: 1, moveMs: 500, handFromWordMs: 0, headFromHandMs: 0, stillBeforeMs: 0,
};
// A choice by eye, not a measurement.
export const eye: Timing = { ...robot, wordShare: 0.4, moveMs: 360, headFromHandMs: -80, stillBeforeMs: 300 };

const Word = Schema.Struct({
  word: Schema.NonEmptyString.check(Schema.isMaxLength(64)),
  start: Schema.Finite.check(Schema.isBetween({ minimum: 0, maximum: 60 })),
  weight: Schema.Finite.check(Schema.isBetween({ minimum: 0, maximum: 1 })),
});
export type Word = typeof Word.Type;
export const Words = Schema.Array(Word).check(
  Schema.isMinLength(1), Schema.isMaxLength(200),
  Schema.makeFilter(words => words.every((w, i) => w.start > (words[i - 1]?.start ?? -1)) || "Put words in increasing start order"),
);
export const TimingInput = Schema.Struct({ settings: Timing, words: Schema.optionalKey(Words) });
export const line: readonly Word[] = [
  { word: "So", start: 0.3, weight: 0.4 },
  { word: "I", start: 0.5, weight: 0.13 },
  { word: "bought", start: 0.7, weight: 0.6 },
  { word: "a", start: 1, weight: 0.07 },
  { word: "crown.", start: 1.15, weight: 1 },
  { word: "It’s", start: 2.6, weight: 0.33 },
  { word: "a", start: 2.8, weight: 0.2 },
  { word: "circuit", start: 2.95, weight: 0.8 },
  { word: "board.", start: 3.35, weight: 0.73 },
  { word: "It", start: 4.8, weight: 0.27 },
  { word: "does", start: 5, weight: 0.67 },
  { word: "nothing.", start: 5.35, weight: 0.93 },
  { word: "I", start: 7, weight: 0.47 },
  { word: "love", start: 7.3, weight: 0.87 },
  { word: "it.", start: 7.65, weight: 0.53 },
];

const move = { w: Schema.Natural, t: Schema.Finite, d: Schema.Finite };
export const TimingPlan = Schema.Struct({
  hands: Schema.Array(Schema.Struct({ ...move, h: Schema.Literals([0, 1]), to: Schema.Natural })),
  head: Schema.Array(Schema.Struct({ ...move, to: Schema.Finite })),
  skipped: Schema.Array(Schema.Natural),
  dropped: Schema.Natural,
  duration: Schema.Finite,
});
export type TimingPlan = typeof TimingPlan.Type;

/** Seconds. t is landing time, d is travel time, w indexes the spoken line. */
export function planTiming(s: Timing, words: readonly Word[] = line): TimingPlan {
  const count = Math.max(1, Math.round(s.wordShare * words.length));
  const travel = s.moveMs / 1000;
  const headTravel = count > 8 ? travel * 0.8 : 0.3;
  const gap = s.stillBeforeMs / 1000;
  const ranked = words.map(({ start, weight }, w) => ({ w, start, weight }))
    .sort((a, b) => b.weight - a.weight).slice(0, count);
  const wanted = ranked.map(({ start, w }, rank) => {
    const t = Math.max(0.12, start + s.handFromWordMs / 1000);
    const nod = rank < (count > 8 ? 15 : 3);
    const turn = Math.max(0.1, t + s.headFromHandMs / 1000);
    return {
      w, t, nod, turn,
      from: nod ? Math.min(t - travel, turn - headTravel) : t - travel,
      until: nod ? Math.max(t, turn) : t,
    };
  });
  const kept: typeof wanted = [];
  const skipped: number[] = [];
  for (const next of wanted) {
    if (!gap || kept.every(m => next.from - m.until >= gap || m.from - next.until >= gap)) kept.push(next);
    else skipped.push(next.w);
  }
  kept.sort((a, b) => a.w - b.w);
  const last: [number, number] = [0, 0];
  const hands = kept.map(({ w, t }, i) => {
    const h: 0 | 1 = i % 2 ? 1 : 0;
    const d = Math.max(0.08, Math.min(travel, t - last[h]));
    last[h] = t;
    return { w, h, t, d, to: (i * 2 + h) % 5 };
  });
  const head = kept.filter(m => m.nod).map(({ w, turn }, i) => ({ w, t: turn, d: headTravel, to: i % 2 ? -9 : 10 }));
  const end = Math.max(words.at(-1)?.start ?? 0, ...kept.map(m => m.until));
  return { hands, head, skipped, dropped: skipped.length, duration: Math.ceil(end + 1) };
}
