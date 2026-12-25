import { Effect, Predicate, Schema } from "effect";

import {
  controlAt,
  controlNames,
  leavesOf,
  namesOf,
  nearest,
  nest,
  under,
} from "./controls.js";
import type { Leaf } from "./controls.js";
import { InvalidPose } from "./errors.js";
import { settleMs } from "./limits.js";
import { policy } from "./policy.js";
import {
  AllowProgramChange,
  ArmsPatch,
  Blend,
  BodyPatch,
  CameraPatch,
  ControlNames,
  EarsPatch,
  EaseMs,
  ExpressionsPatch,
  EyesPatch,
  LightingPatch,
  LiveFlag,
  MouthPatch,
  MuzzlePatch,
  OverrideLipsync,
  Priority,
  PropName,
  PuppetPatch,
  Revision,
  StagePatch,
  TtlMs,
  Vec3,
  WhiskersPatch,
  maxSteps,
} from "./puppet.js";
import type {
  PuppetChoreography,
  PuppetSetRequest,
  PuppetStep,
} from "./puppet.js";

type Json = Schema.Json;

const body = BodyPatch.fields;

const eyes = EyesPatch.fields;

const mouth = MouthPatch.fields;

const muzzle = MuzzlePatch.fields;

const face = ExpressionsPatch.fields;

const whiskers = WhiskersPatch.fields;

const camera = CameraPatch.fields;

const lighting = LightingPatch.fields;

const prop = StagePatch.fields.equip.schema.fields;

const ear = (side: "left" | "right") => {
  const joints = EarsPatch.fields[side].schema.fields;

  return Schema.optionalKey(
    Schema.Struct({
      perk: joints.perk,
      back: joints.back,
      flick: joints.flick,
      base: joints.base_deg,
      mid: joints.mid_deg,
      tip: joints.tip_deg,
    })
  );
};

const arm = (side: "left" | "right") => {
  const {
    target_mm: target,
    pole_deg: pole,
    upperarm_deg: upperarm,
    forearm_deg: forearm,
    paw_deg: paw,
    palm_aim: _palm,
    preset: hand,
    nudge_mm: nudge,
    ...rest
  } = ArmsPatch.fields[side].schema.fields;

  return Schema.optionalKey(
    Schema.Struct({
      target,
      pole,
      upperarm,
      forearm,
      paw,
      hand,
      nudge,
      ...rest,
      palm: Schema.optionalKey(
        Schema.Union([
          Schema.Literals(["relaxed", "desk", "camera", "up", "inward"]),
          Vec3,
        ]).annotate({
          description:
            "Which way the palm faces: relaxed, desk, camera for a wave, up, inward, or [x, y, z] degrees.",
        })
      ),
    })
  );
};

const Slot = Schema.Literals(["headTop", "pawL", "pawR"]);

export const Pose = Schema.Struct({
  body: Schema.optionalKey(
    Schema.Struct({
      lean: body.spine_lean_deg,
      sway: body.spine_sway_deg,
      twist: body.spine_twist_deg,
      move: body.spine_move_mm,
      breathing: body.breath_depth,
      breathRate: body.breath_rate_hz,
      neck: Schema.optionalKey(
        Schema.Struct({
          yaw: body.neck_yaw_deg,
          pitch: body.neck_pitch_deg,
          roll: body.neck_roll_deg,
        })
      ),
      head: Schema.optionalKey(
        Schema.Struct({
          yaw: body.head_yaw_deg,
          pitch: body.head_pitch_deg,
          roll: body.head_roll_deg,
        })
      ),
      headFollow: body.head_follow,
    })
  ),
  eyes: Schema.optionalKey(
    Schema.Struct({
      gaze: Schema.optionalKey(
        Schema.Union([Schema.Literals(["lens", "angles"]), Vec3]).annotate({
          description:
            'Where both eyes look: "lens" for eye contact, [x, y, z] in mm, or "angles" to use gazeYaw and gazePitch.',
        })
      ),
      gazeYaw: eyes.gaze_yaw_deg,
      gazePitch: eyes.gaze_pitch_deg,
      eyeL: Schema.optionalKey(
        Schema.Struct({ yaw: eyes.eye_l_yaw_deg, pitch: eyes.eye_l_pitch_deg })
      ),
      eyeR: Schema.optionalKey(
        Schema.Struct({ yaw: eyes.eye_r_yaw_deg, pitch: eyes.eye_r_pitch_deg })
      ),
      vergence: eyes.vergence_deg,
      pupil: eyes.pupil_l,
      pupilL: eyes.pupil_l,
      pupilR: eyes.pupil_r,
      blink: eyes.blink_l,
      blinkL: eyes.blink_l,
      blinkR: eyes.blink_r,
      squint: eyes.squint_l,
      squintL: eyes.squint_l,
      squintR: eyes.squint_r,
      boggle: eyes.eye_boggle,
      autoBlink: eyes.auto_blink,
    })
  ),
  ears: Schema.optionalKey(
    Schema.Struct({
      both: EarsPatch.fields.both,
      left: ear("left"),
      right: ear("right"),
    })
  ),
  mouth: Schema.optionalKey(
    Schema.Struct({
      jawOpen: mouth.jaw_open,
      aa: mouth.viseme_aa,
      ee: mouth.viseme_ee,
      oh: mouth.viseme_oh,
      th: mouth.viseme_th,
      m: mouth.viseme_m,
      b: mouth.viseme_b,
      voiceGain: mouth.voice_lipsync_gain,
      jaw: mouth.jaw_deg,
      tongue: Schema.optionalKey(
        Schema.Struct({
          base: mouth.tongue_base_deg,
          mid: mouth.tongue_mid_deg,
          tip: mouth.tongue_tip_deg,
        })
      ),
      padPush: muzzle.pad_push,
      noseBob: muzzle.nose_bob,
      upperLipLift: muzzle.upper_lip_lift,
      chinDrop: muzzle.chin_drop,
      noseTwitch: muzzle.nose_twitch,
      smirkL: face.smirk_l,
      smirkR: face.smirk_r,
      sneer: face.sneer,
      cheekPuff: face.cheek_puff,
      lipFunnel: face.lip_funnel,
      bruxing: face.bruxing,
    })
  ),
  whiskers: Schema.optionalKey(
    Schema.Struct({
      fan: whiskers.fan_l,
      fanL: whiskers.fan_l,
      fanR: whiskers.fan_r,
      sweep: whiskers.sweep_l,
      sweepL: whiskers.sweep_l,
      sweepR: whiskers.sweep_r,
      whisking: whiskers.whisking,
    })
  ),
  arms: Schema.optionalKey(
    Schema.Struct({ left: arm("left"), right: arm("right") })
  ),
  camera: Schema.optionalKey(
    Schema.Struct({
      preset: camera.preset,
      pos: camera.pos_mm,
      target: camera.target_mm,
      fov: camera.fov_deg,
      zoom: camera.zoom,
      fstop: camera.dof_fstop,
      focus: camera.focus_mm,
      handheld: camera.handheld,
    })
  ),
  lighting: Schema.optionalKey(
    Schema.Struct({
      key: lighting.key_intensity,
      kelvin: lighting.key_kelvin,
      azimuth: lighting.key_azimuth_deg,
      elevation: lighting.key_elevation_deg,
      rim: lighting.rim_intensity,
      fill: lighting.fill_intensity,
      background: lighting.bg_mode,
    })
  ),
  stage: Schema.optionalKey(
    Schema.Struct({
      equip: Schema.optionalKey(
        Schema.Struct({
          headTop: prop.head_top,
          pawL: prop.paw_l,
          pawR: prop.paw_r,
        })
      ),
      unequip: Schema.optionalKey(
        Schema.Array(Slot).annotate({
          description: "Take props off: headTop, pawL, pawR.",
        })
      ),
      graphic: Schema.optionalKey(
        Schema.Union([
          Schema.Literal("hide"),
          Schema.Struct({
            id: PropName,
            side: Schema.optionalKey(Schema.Literals(["right", "left"])),
          }),
        ]).annotate({
          description: 'Over-the-shoulder card { id, side }, or "hide".',
        })
      ),
    })
  ),
});

const beatOptions = {
  mode: Schema.optionalKey(Blend),
  easeMs: Schema.optionalKey(EaseMs),
  ttlMs: Schema.optionalKey(TtlMs),
};

export const PoseInput = Schema.Struct({
  ...Pose.fields,
  ...beatOptions,
  priority: Schema.optionalKey(Priority),
  live: Schema.optionalKey(LiveFlag),
  revision: Schema.optionalKey(Revision),
  overrideLipsync: Schema.optionalKey(OverrideLipsync),
  allowProgramChange: Schema.optionalKey(AllowProgramChange),
});

const StartMs = Schema.Int.check(
  Schema.isBetween({ minimum: 0, maximum: 600_000 })
).annotate({ description: "When this beat fires, in ms from the start." });

export const BeatInput = Schema.Struct({
  at: StartMs,
  pose: Schema.optionalKey(Schema.Struct({ ...Pose.fields, ...beatOptions })),
  release: Schema.optionalKey(ControlNames),
  easeMs: Schema.optionalKey(EaseMs),
});

export const ChoreographInput = Schema.Struct({
  beats: Schema.Array(BeatInput).check(
    Schema.isMinLength(1),
    Schema.isMaxLength(maxSteps)
  ),
  hold: Schema.optionalKey(
    Schema.Boolean.annotate({
      description:
        "Keep the last pose. Left out, everything it took goes back to live.",
    })
  ),
  endEaseMs: Schema.optionalKey(
    EaseMs.annotate({
      description:
        "How long the way home takes. Default 180. On air at least 60, and a hand takes 467.",
    })
  ),
  priority: Schema.optionalKey(Priority),
  revision: Schema.optionalKey(Revision),
  overrideLipsync: Schema.optionalKey(OverrideLipsync),
  allowProgramChange: Schema.optionalKey(AllowProgramChange),
});

export const ReleaseInput = Schema.Struct({
  paths: Schema.optionalKey(
    ControlNames.annotate({
      description:
        'Controls or groups to let go, such as "arms.left", "eyes.blinkL" or "mouth". Omit for everything in your grant. A scene routine keeps running under perform.',
    })
  ),
  easeMs: Schema.optionalKey(EaseMs),
});

interface Mapped {
  readonly wires: readonly string[];
  readonly write?: (value: Json) => Json;
}

const isPoint = Schema.is(Vec3);

const slotOf = new Map([
  ["headTop", "head_top"],
  ["pawL", "paw_l"],
  ["pawR", "paw_r"],
]);

const gazeOf = (value: Json): Json =>
  isPoint(value) ? { world: value } : value;

const palmOf = (value: Json): Json =>
  isPoint(value) ? { euler: value } : value;

const cardOf = (value: Json): Json =>
  Predicate.isObject(value) ? { show: value } : value;

const slotsOf = (value: Json): Json =>
  Array.isArray(value)
    ? value.map((slot) => slotOf.get(String(slot)) ?? slot)
    : value;

const mapped = (
  group: string,
  wireGroup: string,
  names: Readonly<Record<string, string>>
) =>
  Object.entries(names).map(([pose, wire]): readonly [string, Mapped] => [
    `${group}.${pose}`,
    { wires: [`${wireGroup}.${wire}`] },
  ]);

const both = (group: string, pose: string, wire: string) =>
  [
    `${group}.${pose}`,
    { wires: [`${group}.${wire}_l`, `${group}.${wire}_r`] },
  ] as const;

const earMap = (side: string) =>
  mapped(`ears.${side}`, `ears.${side}`, {
    perk: "perk",
    back: "back",
    flick: "flick",
    base: "base_deg",
    mid: "mid_deg",
    tip: "tip_deg",
  });

const armMap = (side: string): readonly (readonly [string, Mapped])[] => [
  ...mapped(`arms.${side}`, `arms.${side}`, {
    nudge: "nudge_mm",
    target: "target_mm",
    pole: "pole_deg",
    plant: "plant",
    upperarm: "upperarm_deg",
    forearm: "forearm_deg",
    paw: "paw_deg",
    curl: "curl",
    press: "press",
    spread: "spread",
    thumb: "thumb",
    index: "index",
    middle: "middle",
    ring: "ring",
    pinky: "pinky",
    pose: "pose",
    hand: "preset",
  }),
  [`arms.${side}.palm`, { wires: [`arms.${side}.palm_aim`], write: palmOf }],
];

const poseMap = new Map<string, Mapped>([
  ...mapped("body", "body", {
    lean: "spine_lean_deg",
    sway: "spine_sway_deg",
    twist: "spine_twist_deg",
    move: "spine_move_mm",
    breathing: "breath_depth",
    breathRate: "breath_rate_hz",
    "neck.yaw": "neck_yaw_deg",
    "neck.pitch": "neck_pitch_deg",
    "neck.roll": "neck_roll_deg",
    "head.yaw": "head_yaw_deg",
    "head.pitch": "head_pitch_deg",
    "head.roll": "head_roll_deg",
    headFollow: "head_follow",
  }),
  both("eyes", "pupil", "pupil"),
  both("eyes", "blink", "blink"),
  both("eyes", "squint", "squint"),
  ["eyes.gaze", { wires: ["eyes.gaze_target"], write: gazeOf }],
  ...mapped("eyes", "eyes", {
    gazeYaw: "gaze_yaw_deg",
    gazePitch: "gaze_pitch_deg",
    "eyeL.yaw": "eye_l_yaw_deg",
    "eyeL.pitch": "eye_l_pitch_deg",
    "eyeR.yaw": "eye_r_yaw_deg",
    "eyeR.pitch": "eye_r_pitch_deg",
    vergence: "vergence_deg",
    pupilL: "pupil_l",
    pupilR: "pupil_r",
    blinkL: "blink_l",
    blinkR: "blink_r",
    squintL: "squint_l",
    squintR: "squint_r",
    boggle: "eye_boggle",
    autoBlink: "auto_blink",
  }),
  ...mapped("ears.both", "ears.both", { perk: "perk", back: "back" }),
  ...earMap("left"),
  ...earMap("right"),
  ...mapped("mouth", "mouth", {
    jawOpen: "jaw_open",
    aa: "viseme_aa",
    ee: "viseme_ee",
    oh: "viseme_oh",
    th: "viseme_th",
    m: "viseme_m",
    b: "viseme_b",
    voiceGain: "voice_lipsync_gain",
    jaw: "jaw_deg",
    "tongue.base": "tongue_base_deg",
    "tongue.mid": "tongue_mid_deg",
    "tongue.tip": "tongue_tip_deg",
  }),
  ...mapped("mouth", "muzzle", {
    padPush: "pad_push",
    noseBob: "nose_bob",
    upperLipLift: "upper_lip_lift",
    chinDrop: "chin_drop",
    noseTwitch: "nose_twitch",
  }),
  ...mapped("mouth", "expressions", {
    smirkL: "smirk_l",
    smirkR: "smirk_r",
    sneer: "sneer",
    cheekPuff: "cheek_puff",
    lipFunnel: "lip_funnel",
    bruxing: "bruxing",
  }),
  both("whiskers", "fan", "fan"),
  both("whiskers", "sweep", "sweep"),
  ...mapped("whiskers", "whiskers", {
    fanL: "fan_l",
    fanR: "fan_r",
    sweepL: "sweep_l",
    sweepR: "sweep_r",
    whisking: "whisking",
  }),
  ...armMap("left"),
  ...armMap("right"),
  ...mapped("camera", "camera", {
    preset: "preset",
    pos: "pos_mm",
    target: "target_mm",
    fov: "fov_deg",
    zoom: "zoom",
    fstop: "dof_fstop",
    focus: "focus_mm",
    handheld: "handheld",
  }),
  ...mapped("lighting", "lighting", {
    key: "key_intensity",
    kelvin: "key_kelvin",
    azimuth: "key_azimuth_deg",
    elevation: "key_elevation_deg",
    rim: "rim_intensity",
    fill: "fill_intensity",
    background: "bg_mode",
  }),
  ...mapped("stage.equip", "stage.equip", {
    headTop: "head_top",
    pawL: "paw_l",
    pawR: "paw_r",
  }),
  ["stage.unequip", { wires: ["stage.unequip"], write: slotsOf }],
  ["stage.graphic", { wires: ["stage.ots_graphic"], write: cardOf }],
]);

export const posePaths: readonly string[] = [...poseMap.keys()];

export const wiresOf = (path: string) => poseMap.get(path)?.wires ?? [];

const poseOf = new Map(
  [...poseMap].flatMap(([pose, { wires }]) =>
    wires.map((wire) => [wire, pose] as const)
  )
);

export const posePathOf = (wire: string) => poseOf.get(wire) ?? wire;

const isPosePath = (path: string) => poseMap.has(path);

const decodePatch = Schema.decodeUnknownEffect(PuppetPatch, {
  onExcessProperty: "error",
});

const poseGroups: readonly string[] = Object.keys(Pose.fields);

export const toPatch = Effect.fnUntraced(function* toPatch(
  input: typeof Pose.Type
): Effect.fn.Return<typeof PuppetPatch.Type> {
  const pose = Object.fromEntries(
    Object.entries(input).filter(([key]) => poseGroups.includes(key))
  );

  const leaves = leavesOf(pose, isPosePath)
    .toSorted(([a], [b]) => wiresOf(b).length - wiresOf(a).length)
    .flatMap(([path, value]): readonly Leaf[] => {
      const { wires = [], write } = poseMap.get(path) ?? {};

      return wires.map((wire) => [
        wire,
        write === undefined ? value : write(value),
      ]);
    });

  return yield* decodePatch(nest(leaves)).pipe(Effect.orDie);
});

type Options = Partial<Omit<typeof PoseInput.Type, keyof typeof Pose.Type>>;

const flagsOf = ({
  revision,
  overrideLipsync,
  allowProgramChange,
}: Pick<Options, "revision" | "overrideLipsync" | "allowProgramChange">) => ({
  ...(revision === undefined ? {} : { if_revision: revision }),
  ...(overrideLipsync === undefined
    ? {}
    : { override_lipsync: overrideLipsync }),
  ...(allowProgramChange === undefined
    ? {}
    : { allow_program_change: allowProgramChange }),
});

const timingOf = ({
  mode,
  easeMs,
  ttlMs,
}: Pick<Options, "mode" | "easeMs" | "ttlMs">) => ({
  ...(mode === undefined ? {} : { mode }),
  ...(easeMs === undefined ? {} : { ease_ms: easeMs }),
  ...(ttlMs === undefined ? {} : { ttl_ms: ttlMs }),
});

export const toPuppetSet = Effect.fnUntraced(function* toPuppetSet(
  input: typeof PoseInput.Type
): Effect.fn.Return<typeof PuppetSetRequest.Type> {
  const patch = yield* toPatch(input);

  return {
    patch,
    ...timingOf(input),
    ...flagsOf(input),
    ...(input.live === undefined ? {} : { live: input.live }),
    ...(input.priority === undefined ? {} : { priority: input.priority }),
  };
});

const known: readonly string[] = [...new Set([...posePaths, ...controlNames])];

const expand = (path: string): readonly string[] => [
  ...posePaths
    .filter((pose) => under(pose, path))
    .flatMap(wiresOf)
    .flatMap((wire) => {
      const control = controlAt(wire);

      return control === undefined ? [] : namesOf(control);
    }),
  ...controlNames.filter((name) => under(name, path)),
];

export const toControlNames = Effect.fnUntraced(function* toControlNames(
  paths: readonly string[]
) {
  if (paths.length === 0) {
    return yield* InvalidPose.because([], "No controls selected. Name a control or omit paths to release everything in your grant.");
  }
  const expanded = paths.map((path) => ({ path, names: expand(path) }));
  const unknown = expanded.filter(({ names }) => names.length === 0);

  if (unknown.length > 0) {
    const wrong = unknown.map(({ path }) => path);
    const guesses = wrong.flatMap((path) => nearest(path, known)).join(" or ");

    return yield* InvalidPose.because(
      wrong,
      `No control is called ${wrong.join(", ")}. Nothing was let go. Fix: did you mean ${guesses}?`
    );
  }

  if (paths.includes("all")) return ["all"];
  return [...new Set(expanded.flatMap(({ names }) => names))];
});

const toStep = Effect.fnUntraced(function* toStep({
  at,
  pose,
  release,
  easeMs,
}: typeof BeatInput.Type): Effect.fn.Return<
  typeof PuppetStep.Type,
  InvalidPose
> {
  return {
    at_ms: at,
    ...(easeMs === undefined ? {} : { ease_ms: easeMs }),
    ...(pose === undefined
      ? {}
      : { patch: yield* toPatch(pose), ...timingOf(pose) }),
    ...(release === undefined
      ? {}
      : { release: yield* toControlNames(release) }),
  };
});

const homeward = (
  steps: readonly (typeof PuppetStep.Type)[],
  easeMs: number
): typeof PuppetStep.Type => ({
  at_ms: Math.max(
    ...steps.map(
      ({ at_ms, ease_ms = policy.ease_ms, patch }) =>
        at_ms + settleMs(patch, ease_ms)
    )
  ),
  ease_ms: easeMs,
  release: ["all"],
});

export const toChoreography = Effect.fnUntraced(function* toChoreography(
  input: typeof ChoreographInput.Type
) {
  const steps = yield* Effect.forEach(input.beats, toStep);

  const routine: typeof PuppetChoreography.Type = {
    steps:
      input.endEaseMs === undefined || input.hold === true
        ? steps
        : [...steps, homeward(steps, input.endEaseMs)],
    ...(input.hold === undefined ? {} : { hold: input.hold }),
    ...(input.priority === undefined ? {} : { priority: input.priority }),
    ...flagsOf(input),
  };

  return routine;
});
