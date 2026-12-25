import type { TimingPlan, Word } from "./timing.js";

const rest = { raise: 0, out: 0, turn: 0, bend: 0, curl: 0 };
const poses = [
  { raise: 0.21, out: 0.52, turn: 0.36, bend: -0.42, curl: 0 },
  { raise: 0.1, out: 0.53, turn: -0.58, bend: -0.16, curl: 0.26 },
  { raise: 0.26, out: -0.69, turn: 0.52, bend: 0.14, curl: 0.09 },
  { raise: 0.23, out: 0.43, turn: 0.55, bend: -0.24, curl: 0 },
  { raise: 0.15, out: 0.16, turn: 0.1, bend: -0.42, curl: 0 },
] as const;
const accent = { raise: 0.64, out: 0.94, turn: 0.4, bend: 0.2, curl: 0 };
// Four ticks at full stretch can only draw 84% of the reach from rest.
const quickAccent = { raise: 0.6, out: 0.84, turn: 0.4, bend: 0.2, curl: 0 };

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
  // Hands are in word order, so a tie goes to the first landing.
  const weight = (w: number) => words[w]?.weight ?? 0;
  let strongest = plan.hands[0];
  for (const m of plan.hands) {
    if (!strongest || weight(m.w) > weight(strongest.w)) strongest = m;
  }
  const hands = plan.hands.map(m => ({
    ...m, to: m === strongest ? (m.d < 0.2 ? quickAccent : accent) : poses[m.to] ?? rest,
  }));
  const tracks = [hands.filter(m => m.h === 0), hands.filter(m => m.h === 1)] as const;
  // Let an extended arm settle only if there's room before its next stroke.
  if (strongest) {
    const { h, w } = strongest;
    const track = tracks[h];
    const index = track.findIndex(m => m.w === w);
    const next = track[index + 1];
    const t = strongest.t + 1.8;
    if (t <= (next ? next.t - next.d : plan.duration - 0.7)) {
      track.splice(index + 1, 0, { ...strongest, t, d: 1, to: poses[1] });
    }
  }
  // live.rs smooths the drawn arms again at 14/s. Solve that one-frame
  // blend for the rig target so the picture lands on time at 30 fps.
  const mix = 1 - Math.exp(-14 / 30);
  const previous: [typeof rest, typeof rest] = [{ ...rest }, { ...rest }];
  return Array.from({ length: plan.duration * 30 + 1 }, (_, frame) => {
    const t = frame / 30;
    const hold = 1 - ease((t - plan.duration + 0.7) / 0.6);
    function at<A extends number | typeof rest>(moves: readonly { t: number; d: number; to: A }[], target: (to: A) => number) {
      let value = 0;
      for (const m of moves) {
        const u = (t - m.t + m.d) / m.d;
        // Give a short sweep its speed at the start, before smoothing clips it.
        const progress = m.to === quickAccent ? 1 - Math.pow(1 - Math.max(0, Math.min(1, u)), 3) : ease(u);
        value += (target(m.to) - value) * progress;
      }
      return Math.round(value * hold * 1000) / 1000;
    }
    function paw(h: 0 | 1) {
      function value(key: keyof typeof rest) {
        const next = at(tracks[h], pose => pose[key]);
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
