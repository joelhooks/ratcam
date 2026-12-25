import { Match, Predicate, Schema } from "effect";

import { under } from "./controls.js";
import type { Flat, Numbers } from "./limits.js";
import { propOff } from "./limits.js";
import { Vec3 } from "./puppet.js";
import type { Held, PuppetSetRequest } from "./puppet.js";

type Json = Schema.Json;

type Catalogue = typeof import("./generated.js").commands;
type Fallback = "gesture.release" | "gesture.play" | "gaze.target" | "live.set" |
  "fit.equip" | "rig.set" | "rig.reset" | "performance.stop" | "performance.play" | "expression.apply";
export type LegacyCommand = {
  [N in Fallback]: { readonly command: N; readonly params: Catalogue[N]["contract"]["input"]["Type"] }
}[Fallback];

type RigField = Exclude<keyof import("./generated.js").RigSetInput, "relative">;
export type LegacyRig = Pick<import("./generated.js").RigParams, RigField> &
  Readonly<Record<string, number | boolean>>;

const single = new Map<string, RigField>([
  ["body.head_yaw_deg", "head_yaw"],
  ["body.head_pitch_deg", "head_pitch"],
  ["body.head_roll_deg", "head_roll"],
  ["body.head_follow", "head_follow"],
  ["eyes.eye_boggle", "eye_boggle"],
  ["eyes.auto_blink", "auto_blink"],
  ["mouth.jaw_open", "jaw_open"],
  ["muzzle.nose_twitch", "nose_twitch"],
  ["expressions.bruxing", "bruxing"],
  ["expressions.cheek_puff", "cheek_puff"],
  ["whiskers.whisking", "whisking"],
]);

interface Pair {
  readonly field: RigField;
  readonly both: string;
  readonly left: string;
  readonly right: string;
}

const pairs: readonly Pair[] = [
  {
    field: "lids",
    both: "eyes.blink",
    left: "eyes.blink_l",
    right: "eyes.blink_r",
  },
  {
    field: "gaze_yaw",
    both: "eyes.gaze_yaw_deg",
    left: "eyes.eye_l_yaw_deg",
    right: "eyes.eye_r_yaw_deg",
  },
  {
    field: "gaze_pitch",
    both: "eyes.gaze_pitch_deg",
    left: "eyes.eye_l_pitch_deg",
    right: "eyes.eye_r_pitch_deg",
  },
  {
    field: "ear_flatten",
    both: "ears.both.back",
    left: "ears.left.back",
    right: "ears.right.back",
  },
  {
    field: "ear_rotate",
    both: "ears.both.perk",
    left: "ears.left.perk",
    right: "ears.right.perk",
  },
  {
    field: "whisker_fan",
    both: "whiskers.fan",
    left: "whiskers.fan_l",
    right: "whiskers.fan_r",
  },
  {
    field: "whisker_sweep",
    both: "whiskers.sweep",
    left: "whiskers.sweep_l",
    right: "whiskers.sweep_r",
  },
];

const pairedPaths = new Set(
  pairs.flatMap(({ both, left, right }) => [both, left, right])
);

const poseGestures = new Map<Json, LegacyCommand>([
  ["planted", { command: "gesture.release", params: {} }],
  ["talking", { command: "gesture.play", params: { name: "beat" } }],
  ["waving", { command: "gesture.play", params: { name: "wave" } }],
]);

export const legacyNames: ReadonlySet<string> = new Set([
  ...single.keys(),
  ...pairedPaths,
  "eyes.gaze_target",
  "arms.left.pose",
  "arms.right.pose",
  "lighting.bg_mode",
  "stage.head_top",
  "stage.paw_l",
  "stage.paw_r",
]);


const World = Schema.Struct({ world: Vec3 });

const isWorld = Schema.is(World);

export interface LegacyPlan {
  readonly rig: LegacyRig;
  readonly commands: readonly LegacyCommand[];
  readonly applied: readonly string[];
  readonly unsupported: readonly string[];
  readonly notes: readonly string[];
}

const nothing: LegacyPlan = {
  rig: {},
  commands: [],
  applied: [],
  unsupported: [],
  notes: [],
};

const merge = (a: LegacyPlan, b: LegacyPlan): LegacyPlan => ({
  rig: { ...a.rig, ...b.rig },
  commands: [...a.commands, ...b.commands],
  applied: [...a.applied, ...b.applied],
  unsupported: [...a.unsupported, ...b.unsupported],
  notes: [...a.notes, ...b.notes],
});

const planPair =
  (numbers: ReadonlyMap<string, Numbers>) =>
  ({ field, both, left, right }: Pair): LegacyPlan => {
    const sideOf = (name: string) =>
      (numbers.get(name) ?? numbers.get(both))?.[0];

    const value = sideOf(left);
    const names = [both, left, right].filter((name) => numbers.has(name));

    if (names.length === 0) {
      return nothing;
    }

    return value !== undefined && value === sideOf(right)
      ? { ...nothing, rig: { [field]: value }, applied: names }
      : { ...nothing, unsupported: names };
  };

const planNumber = ([name, values]: readonly [string, Numbers]): LegacyPlan => {
  const field = single.get(name);
  const [value] = values;

  return field === undefined || value === undefined
    ? { ...nothing, unsupported: [name] }
    : { ...nothing, rig: { [field]: value }, applied: [name] };
};

const planGaze = (value: Json): LegacyPlan => {
  const applied = ["eyes.gaze_target"];

  if (isWorld(value)) {
    return {
      ...nothing,
      applied,
      commands: [{ command: "gaze.target", params: { point: value.world } }],
    };
  }

  return {
    ...nothing,
    applied,
    commands:
      value === "lens"
        ? [{ command: "gaze.target", params: { view: "persp" } }]
        : [],
  };
};

const planBackground = (value: Json): LegacyPlan => {
  const name = "lighting.bg_mode";

  return value === "transparent"
    ? { ...nothing, unsupported: [name] }
    : {
        ...nothing,
        applied: [name],
        commands: [
          {
            command: "live.set",
            params: {
              chroma: value === "chroma",
              room_light: value === "room",
            },
          },
        ],
      };
};

const planArmPose = (name: string, value: Json): LegacyPlan => {
  const command = poseGestures.get(value);

  return command === undefined
    ? { ...nothing, unsupported: [name] }
    : {
        ...nothing,
        applied: [name],
        commands: [command],
        notes: ["this ratcam plays its own gesture and picks the paw itself"],
      };
};

const planProp = (name: string, value: Json): LegacyPlan =>
  Predicate.isString(value) && value !== propOff
    ? {
        ...nothing,
        applied: [name],
        commands: [{ command: "fit.equip", params: { id: value } }],
      }
    : {
        ...nothing,
        unsupported: [name],
        notes: ["take a prop off this ratcam by its id: puppet.unequip(id)"],
      };

const planPick = ([name, value]: readonly [string, Json]): LegacyPlan =>
  Match.value(name).pipe(
    Match.when("eyes.gaze_target", () => planGaze(value)),
    Match.when("eyes.auto_blink", () => ({
      ...nothing,
      applied: [name],
      rig: { auto_blink: value === true },
    })),
    Match.when("lighting.bg_mode", () => planBackground(value)),
    Match.whenOr("arms.left.pose", "arms.right.pose", () =>
      planArmPose(name, value)
    ),
    Match.whenOr("stage.head_top", "stage.paw_l", "stage.paw_r", () =>
      planProp(name, value)
    ),
    Match.orElse((): LegacyPlan => ({ ...nothing, unsupported: [name] }))
  );

// Resolve deltas before clamping. A relative rig.set would let repeated
// additions walk straight past the absolute puppet limits.
export const addToRig = ({ numbers, picks }: Flat, rig: LegacyRig): Flat => ({
  numbers: new Map([...numbers].map(([name, values]) => {
    const field = single.get(name) ?? pairs.find(({ both, left, right }) =>
      name === both || name === left || name === right)?.field;
    const base = field === undefined ? undefined : rig[field];
    return [name, typeof base === "number" ? values.map(value => base + value) : values];
  })),
  picks,
});

export const planFlat = ({ numbers, picks }: Flat): LegacyPlan =>
  [
    ...pairs.map(planPair(numbers)),
    ...[...numbers].filter(([name]) => !pairedPaths.has(name)).map(planNumber),
    ...[...picks].map(planPick),
  ].reduce(merge, nothing);

export const lostOptions = ({
  ease_ms = 0,
  live = false,
  priority,
}: Partial<typeof PuppetSetRequest.Type>): readonly string[] => [
  ...(ease_ms > 0 ? ["this ratcam can't ease, so the move snaps"] : []),
  ...(live ? ["this ratcam logs every call, live or not"] : []),
  ...(priority === undefined
    ? []
    : ["this ratcam has no priorities; the latest call wins"]),
];

export const rigSet = (rig: LegacyRig): readonly LegacyCommand[] =>
  Object.keys(rig).length === 0 ? [] : [{ command: "rig.set", params: rig }];

export const commandsOf = (plan: LegacyPlan): readonly LegacyCommand[] => [
  ...rigSet(plan.rig),
  ...plan.commands,
];

const fieldsUnder = (name: string): readonly string[] => [
  ...[...single].flatMap(([control, field]) =>
    under(control, name) ? [field] : []
  ),
  ...pairs.flatMap(({ field, both, left, right }) =>
    [both, left, right].some((path) => under(path, name)) ? [field] : []
  ),
  ...(under("eyes.gaze_target", name) ? ["gaze_yaw", "gaze_pitch"] : []),
];

export const restOf = (names: readonly string[], idle: LegacyRig): LegacyRig =>
  Object.fromEntries(
    [...new Set(names.flatMap(fieldsUnder))].flatMap((field) => {
      const value = idle[field];

      return value === undefined ? [] : [[field, value] as const];
    })
  );

export const releasesGesture = (names: readonly string[]) =>
  names.some(
    (name) => under("arms.left.pose", name) || under("arms.right.pose", name)
  );

const same = (
  a: number | boolean | undefined,
  b: number | boolean | undefined
) =>
  Predicate.isNumber(a) && Predicate.isNumber(b)
    ? Math.abs(a - b) < 1e-3
    : a === b;

export const atRest = (rig: LegacyRig, idle: LegacyRig) =>
  Object.keys(idle).every(field => same(rig[field], idle[field]));

export const legacyHeld = (
  rig: LegacyRig,
  idle: LegacyRig
): readonly (typeof Held.Type)[] =>
  [
    ...[...single].map(([name, field]) => ({ field, names: [name] })),
    ...pairs.map(({ field, left, right }) => ({ field, names: [left, right] })),
  ].flatMap(({ field, names }) =>
    same(rig[field], idle[field])
      ? []
      : names.map((control) => ({
          control,
          mode: "override" as const,
          value: String(rig[field]),
          weight: 1,
          ends_ms: null,
          by_script: false,
        }))
  );
