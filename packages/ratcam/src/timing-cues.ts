import type { TimingPlan, Word } from "./timing.js";

const rest = { raise: 0, out: 0, turn: 0, bend: 0, curl: 0 };
const poses = [
  { raise: 0.29, out: -0.67, turn: 0.55, bend: -0.16, curl: 0.12 },
  { raise: 0.08, out: -0.12, turn: -0.35, bend: -0.32, curl: 0.65 },
  { raise: 0.14, out: -0.48, turn: -0.22, bend: 0.17, curl: 0.14 },
  { raise: 0.17, out: -0.32, turn: 0.72, bend: 0.1, curl: 0.05 },
  { raise: 0.12, out: -0.84, turn: 0.15, bend: -0.16, curl: 0.45 },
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
    return { t, command: "rig.set", params: {
      ...paw(0), ...paw(1), head_yaw: at(plan.head, yaw => yaw),
      ...(speaking ? {} : { jaw_open: Math.round(mouth(words, t) * 1000) / 1000 }),
    } };
  });
}
