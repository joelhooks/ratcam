import type { TimingPlan, Word } from "./timing.js";

const rest = { raise: 0, out: 0, turn: 0, bend: 0, curl: 0 };
const poses = [
  { raise: 0.02, out: 0.56, turn: 0.05, bend: -0.06, curl: 0 },
  { raise: 0.12, out: -0.23, turn: 0.35, bend: -0.18, curl: 0.38 },
  { raise: 0.21, out: -0.54, turn: 0.45, bend: 0.14, curl: 0.09 },
  { raise: 0.01, out: 0.37, turn: -0.03, bend: -0.08, curl: 0.01 },
  { raise: 0.09, out: -0.43, turn: -0.18, bend: -0.15, curl: 0.22 },
];

function ease(u: number) {
  return u <= 0 ? 0 : u >= 1 ? 1 : u * u * (3 - 2 * u);
}

function arm(side: "l" | "r", pose: typeof rest) {
  return {
    [`arm_${side}_raise`]: pose.raise, [`arm_${side}_out`]: pose.out,
    [`arm_${side}_turn`]: pose.turn, [`paw_${side}_bend`]: pose.bend, [`paw_${side}_curl`]: pose.curl,
  };
}

function mouth(words: readonly Word[], t: number) {
  const i = words.findLastIndex(w => w.start <= t);
  const word = words[i];
  if (!word) return 0;
  const length = Math.min(0.27, (words[i + 1]?.start ?? Infinity) - word.start);
  return Math.sin(Math.PI * Math.min(1, (t - word.start) / length)) * (0.38 + word.weight * 0.42);
}

// Blend successive targets in landing order, including moves already underway.
export function timingCues(plan: TimingPlan, words: readonly Word[], speaking: boolean) {
  // A turn can't start before the first picture. Keep its landing time.
  const head = plan.head.map(m => ({ ...m, d: Math.min(m.t, m.d) }));
  const tracks = [plan.hands.filter(m => m.h === 0), plan.hands.filter(m => m.h === 1)] as const;
  // live.rs smooths the drawn arms again at 14/s. Solve that one-frame
  // blend for the rig target so the picture lands on time at 30 fps.
  const mix = 1 - Math.exp(-14 / 30);
  const previous: [typeof rest, typeof rest] = [{ ...rest }, { ...rest }];
  return Array.from({ length: plan.duration * 30 + 1 }, (_, frame) => {
    const t = frame / 30;
    const hold = 1 - ease((t - plan.duration + 0.7) / 0.6);
    function at(moves: TimingPlan["head"], target: (to: number) => number) {
      let value = 0;
      for (const m of moves) value += (target(m.to) - value) * ease((t - m.t + m.d) / m.d);
      return Math.round(value * hold * 1000) / 1000;
    }
    function paw(h: 0 | 1) {
      function value(key: keyof typeof rest) {
        const next = at(tracks[h], i => poses[i]?.[key] ?? 0);
        const before = previous[h][key];
        const target = before + (next - before) / mix;
        const min = key === "raise" || key === "curl" ? 0 : -1;
        const safe = Math.max(min, Math.min(key === "raise" ? 0.75 : 1, target));
        previous[h][key] = before + mix * (safe - before);
        return Math.round(safe * 1000) / 1000;
      }
      return arm(h ? "r" : "l", {
        raise: value("raise"), out: value("out"), turn: value("turn"), bend: value("bend"), curl: value("curl"),
      });
    }
    // The live clock fires cues on the next tick. Put each sample halfway
    // between ticks so small scheduling jitter won't skip a smoothing target.
    return { t: Math.max(0, t - 0.5 / 30), command: "rig.set", params: {
      ...paw(0), ...paw(1), head_yaw: at(head, yaw => yaw),
      ...(speaking ? {} : { jaw_open: Math.round(mouth(words, t) * 1000) / 1000 }),
    } };
  });
}
