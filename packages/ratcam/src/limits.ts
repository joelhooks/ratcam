import { Effect, Predicate, Schema } from "effect";

import { controlAt, patchLeaves } from "./controls.js";
import type { ControlInfo } from "./controls.js";
import { InvalidPose } from "./errors.js";
import { policy, poseSettleMs } from "./policy.js";
import {
  cameraPresets,
  handControls,
  handPresets,
  propSlots,
} from "./puppet.js";
import type {
  Clamped,
  PuppetChoreography,
  PuppetPatch,
  armPoses,
} from "./puppet.js";

type Json = Schema.Json;

export type Numbers = readonly number[];

export interface Flat {
  readonly numbers: ReadonlyMap<string, Numbers>;
  readonly picks: ReadonlyMap<string, Json>;
}

type HandPreset = (typeof handPresets)[number];

type CameraPreset = (typeof cameraPresets)[number];

type ArmPose = (typeof armPoses)[number];

export const hands: Readonly<Record<HandPreset, Numbers>> = {
  relaxed: [0, 0, 0, 0, 0, 0, 0],
  open: [-0.9, 0.5, -0.3, -0.9, -0.9, -0.9, -0.9],
  fist: [1, -0.3, 0.9, 1, 1, 1, 1],
  point: [0.9, 0, 0.7, -1, 0.9, 1, 1],
  peace: [0.6, 0.5, 0.8, -0.8, -0.6, 0.55, 0.7],
  pinch: [0.35, 0, 0.75, 0.6, 0.35, 0.25, 0.2],
  hold: [0.6, 0.1, 0.6, 0.6, 0.6, 0.6, 0.6],
};

interface Shot {
  readonly pos: Numbers;
  readonly target: Numbers;
  readonly fov: number;
}

const front = [0, 30, 320];

export const shots: Readonly<Record<CameraPreset, Shot>> = {
  desk: { pos: front, target: [0, 15, 10], fov: 14.5 },
  close: { pos: front, target: [0, 20, 10], fov: 10.5 },
  wide: { pos: front, target: [0, 10, 5], fov: 21 },
  three_quarter: { pos: [180, 40, 260], target: [0, 16, 0], fov: 15 },
  profile: { pos: [320, 30, 0], target: [0, 16, 0], fov: 15 },
};

const isHand = Schema.is(Schema.Literals(handPresets));

const isShot = Schema.is(Schema.Literals(cameraPresets));

const isNumbers = Schema.is(Schema.Array(Schema.Finite));

const isSlots = Schema.is(Schema.Array(Schema.Literals(propSlots)));

export const numbersOf = (value: Json): Numbers | undefined => {
  if (Predicate.isNumber(value)) {
    return [value];
  }

  return isNumbers(value) ? value : undefined;
};

export const propOff = "off";

const openHand = (group: string, value: Json) => {
  if (!isHand(value)) {
    return [];
  }

  const preset: HandPreset = value;

  return handControls.map((name, index): readonly [string, Numbers] => [
    `${group}.${name}`,
    [hands[preset][index] ?? 0],
  ]);
};

const openShot = (value: Json): readonly (readonly [string, Numbers])[] => {
  if (!isShot(value)) {
    return [];
  }

  const preset: CameraPreset = value;
  const { pos, target, fov } = shots[preset];

  return [
    ["camera.pos_mm", pos],
    ["camera.target_mm", target],
    ["camera.fov_deg", [fov]],
    ["camera.zoom", [1]],
  ];
};

const cardOf = (value: Json): Json =>
  Predicate.hasProperty(value, "show") && Predicate.isObject(value.show)
    ? { show: { side: "right", ...value.show } }
    : value;

const contradiction = (patch: typeof PuppetPatch.Type) => {
  for (const side of ["left", "right"] as const) {
    const arm = patch.arms?.[side];

    const turns = [arm?.upperarm_deg, arm?.forearm_deg];

    const free = [
      ...turns,
      arm?.target_mm,
      arm?.pole_deg,
      arm?.paw_deg,
      arm?.palm_aim,
    ];

    if (
      arm?.target_mm !== undefined &&
      turns.some((given) => given !== undefined)
    ) {
      return InvalidPose.because(
        [`arms.${side}.target_mm`],
        `arms.${side} has a target and joint turns. The target works the arm out, so the two would fight. Fix: send \`target\`, or \`upperarm\` and \`forearm\`, not both.`
      );
    }

    if (arm?.pose !== undefined && free.some((given) => given !== undefined)) {
      return InvalidPose.because(
        [`arms.${side}.pose`],
        `arms.${side} has a named pose and its own arm movement. The pose's light and wrist twist are only right as made. Fix: send \`pose\` alone, with fingers if you like.`
      );
    }
  }

  const both = (patch.stage?.unequip ?? []).filter(
    (slot) => patch.stage?.equip?.[slot] !== undefined
  );

  return both.length === 0
    ? undefined
    : InvalidPose.because(
        both.map((slot) => `stage.${slot}`),
        `${both.join(", ")} is in both equip and unequip. Only one can happen. Fix: keep the one you mean.`
      );
};

export const checkPatch = Effect.fnUntraced(function* checkPatch(
  patch: typeof PuppetPatch.Type
) {
  const problem = contradiction(patch);

  if (problem !== undefined) {
    return yield* problem;
  }

  return yield* Effect.void;
});

export const openOut = Effect.fnUntraced(function* openOut(
  patch: typeof PuppetPatch.Type
): Effect.fn.Return<Flat, InvalidPose> {
  yield* checkPatch(patch);

  const numbers = new Map<string, Numbers>();
  const picks = new Map<string, Json>();
  const leaves = patchLeaves(patch);

  for (const [path, value] of leaves) {
    const opened =
      path === "camera.preset"
        ? openShot(value)
        : openHand(path.replace(/\.preset$/u, ""), value);

    for (const [name, given] of path.endsWith(".preset") ? opened : []) {
      numbers.set(name, given);
    }
  }

  for (const [path, value] of leaves) {
    const given = numbersOf(value);

    if (controlAt(path)?.kind === "number" && given !== undefined) {
      numbers.set(path, given);
    } else if (path === "stage.unequip" && isSlots(value)) {
      for (const slot of value) {
        picks.set(`stage.${slot}`, propOff);
      }
    } else if (!path.endsWith(".preset")) {
      const [name = path] = controlAt(path)?.names ?? [path];
      picks.set(name, cardOf(value));
    }
  }

  return { numbers, picks };
});

export const flatNames = ({ numbers, picks }: Flat): readonly string[] => [
  ...numbers.keys(),
  ...picks.keys(),
];

export const spanOf = (
  { hard, safe }: ControlInfo,
  index: number,
  onAir: boolean
): readonly [number, number] =>
  (onAir ? safe : hard)[index] ?? [-Infinity, Infinity];

export const clampFlat = (
  { numbers, picks }: Flat,
  { onAir, additive }: { readonly onAir: boolean; readonly additive: boolean }
) => {
  const clamped: (typeof Clamped.Type)[] = [];

  const kept = [...numbers].map(([control, values]) => {
    const info = controlAt(control);

    const used = values.map((asked, index) => {
      const [low, high] =
        info === undefined ? [-Infinity, Infinity] : spanOf(info, index, onAir);

      const [least, most] = additive ? [low - high, high - low] : [low, high];
      const value = Math.min(Math.max(asked, least), most);

      if (value !== asked) {
        clamped.push({ control, asked, used: value });
      }

      return value;
    });

    return [control, used] as const;
  });

  return { flat: { numbers: new Map(kept), picks }, clamped };
};

type Patch = typeof PuppetPatch.Type;

const slowest = (poses: readonly (ArmPose | undefined)[]) =>
  Math.max(
    0,
    ...poses.map((pose) => (pose === undefined ? 0 : poseSettleMs[pose]))
  );

const namedMs = ({ arms }: Patch = {}) =>
  slowest([arms?.left?.pose, arms?.right?.pose]);

const plantedAlone = ({ arms }: Patch) =>
  [arms?.left, arms?.right].some(
    (arm) => arm?.plant !== undefined && arm.target_mm === undefined
  );

export const settleMs = (patch: Patch = {}, ease: number = policy.ease_ms) =>
  Math.max(
    ease,
    namedMs(patch),
    plantedAlone(patch) ? poseSettleMs.planted : 0
  );

type Choreography = typeof PuppetChoreography.Type;

export const lastStepMs = ({ steps }: Choreography) =>
  Math.max(
    ...steps.map(
      ({ at_ms, ease_ms = policy.ease_ms, patch }) =>
        at_ms + Math.max(ease_ms, namedMs(patch))
    )
  );
