import { Schema } from "effect";

export const controlKey = "ratcamControl";

export const Vec2 = Schema.Tuple([Schema.Finite, Schema.Finite]);

export const Vec3 = Schema.Tuple([Schema.Finite, Schema.Finite, Schema.Finite]);

export const ControlMeta = Schema.Struct({
  kind: Schema.Literals(["number", "choice"]),
  about: Schema.String,
  unit: Schema.String,
  rest: Schema.Json,
  hard: Schema.Array(Vec2),
  safe: Schema.Array(Vec2),
  example: Schema.optionalKey(Schema.Json),
  names: Schema.optionalKey(Schema.Array(Schema.String)),
});

type Span = typeof Vec2.Type;

interface Range {
  readonly unit: string;
  readonly hard: Span;
  readonly safe?: Span;
  readonly rest?: number;
}

const spanText = ([low, high]: Span) => `${low} to ${high}`;

const spansText = (spans: readonly Span[]) =>
  [...new Set(spans.map(spanText))].join(" / ");

export const rangeText = (hard: readonly Span[], safe: readonly Span[]) => {
  const wide = spansText(hard);
  const tight = spansText(safe);

  if (wide === tight) {
    return wide;
  }

  return tight === "0 to 0" ? `${wide}, film only` : `${wide}, on air ${tight}`;
};

const numberMeta = (
  about: string,
  unit: string,
  rest: Schema.Json,
  hard: readonly Span[],
  safe: readonly Span[]
) => ({
  description: `${about}. ${rangeText(hard, safe)} (${unit}). Rest ${JSON.stringify(rest)}.`,
  [controlKey]: ControlMeta.make({
    kind: "number",
    about,
    unit,
    rest,
    hard,
    safe,
  }),
});

const one = (
  about: string,
  { unit, hard, safe = hard, rest = 0 }: Range
) =>
  Schema.optionalKey(
    Schema.Finite.annotate(numberMeta(about, unit, rest, [hard], [safe]))
  );

const pair = (about: string, { unit, hard, safe = hard }: Range) =>
  Schema.optionalKey(
    Vec2.annotate(numberMeta(about, unit, [0, 0], [hard, hard], [safe, safe]))
  );

const spans = (limit: number): readonly Span[] => [
  [-limit, limit],
  [-limit, limit],
  [-limit, limit],
];

const turn = (
  about: string,
  hard: number,
  safe: number
) =>
  Schema.optionalKey(
    Vec3.annotate(
      numberMeta(about, "deg", [0, 0, 0], spans(hard), spans(safe))
    )
  );

const place = (
  about: string,
  rest: typeof Vec3.Type,
  hard: readonly Span[],
  safe: readonly Span[]
) =>
  Schema.optionalKey(
    Vec3.annotate(numberMeta(about, "mm", rest, hard, safe))
  );

interface ChoiceExtra {
  readonly names?: readonly string[];
}

const choiceMeta = (
  about: string,
  rest: Schema.Json,
  example: Schema.Json,
  { names }: ChoiceExtra = {}
) => ({
  description: `${about}. Rest ${JSON.stringify(rest)}.`,
  [controlKey]: ControlMeta.make({
    kind: "choice",
    about,
    unit: "",
    rest,
    hard: [],
    safe: [],
    example,
    ...(names === undefined ? {} : { names }),
  }),
});

const degrees = (
  hard: number,
  safe: number
): Range => ({ unit: "deg", hard: [-hard, hard], safe: [-safe, safe] });

const amount = (most = 1): Range => ({
  unit: "0..1",
  hard: [0, 1],
  safe: [0, most],
});

export const BodyPatch = Schema.Struct({
  spine_lean_deg: one("Chest toward the camera (+) or back", {
    unit: "deg",
    hard: [-12, 15],
    safe: [-5, 5],
  }),
  spine_sway_deg: one(
    "Chest tipped to his left (+)",
    degrees(10, 4)
  ),
  spine_twist_deg: one(
    "Chest turned to his left (+)",
    degrees(15, 5)
  ),
  spine_move_mm: place("Chest moved", [0, 0, 0], spans(6), spans(3.3)),
  breath_depth: one("Size of a breath. 0 holds it, 2 heaves", {
    unit: "x",
    hard: [0, 2],
    safe: [0, 1.5],
    rest: 1,
  }),
  breath_rate_hz: one("Breaths a second", {
    unit: "Hz",
    hard: [0.05, 1],
    safe: [0.15, 0.6],
    rest: 0.27,
  }),
  neck_yaw_deg: one(
    "Neck turned to his left (+)",
    degrees(20, 8)
  ),
  neck_pitch_deg: one("Neck up (+) or down", degrees(15, 6)),
  neck_roll_deg: one(
    "Neck tipped to his left (+)",
    degrees(15, 6)
  ),
  head_yaw_deg: one("Head turned to his left (+)", degrees(45, 20)),
  head_pitch_deg: one("Head up (+) or down", degrees(30, 12)),
  head_roll_deg: one("Head tipped to his left (+)", degrees(30, 12)),
  head_follow: one("How far the head goes with the gaze", {
    ...amount(1),
    rest: 0.3,
  }),
});

const eyeTurn = (about: string) =>
  one(about, degrees(20, 20));

export const EyesPatch = Schema.Struct({
  gaze_target: Schema.optionalKey(
    Schema.Union([
      Schema.Literals(["lens", "angles"]),
      Schema.Struct({ world: Vec3 }),
    ]).annotate(
      choiceMeta(
        'Where both eyes look: "lens" for eye contact, a place in mm, or "angles" to use the gaze angles',
        "lens",
        "lens"
      )
    )
  ),
  auto_blink: Schema.optionalKey(
    Schema.Boolean.annotate(choiceMeta("Let him blink on his own", true, false))
  ),
  gaze_yaw_deg: one(
    'With gaze "angles": where he looks from his own face, to his left (+)',
    degrees(60, 40)
  ),
  gaze_pitch_deg: one('With gaze "angles": the same, up (+)', degrees(45, 25)),
  blink: one("Both lids. 1 is shut", amount(1)),
  squint: one("Both eyes narrowed", amount(1)),
  pupil: one("Both pupils. 0 pinned, 0.5 at rest, 1 wide", {
    unit: "0..1",
    hard: [0, 1],
    safe: [0.25, 0.8],
    rest: 0.5,
  }),
  eye_l_yaw_deg: eyeTurn("Left eye toward his left (+)"),
  eye_l_pitch_deg: eyeTurn("Left eye up (+)"),
  eye_r_yaw_deg: eyeTurn("Right eye toward his left (+)"),
  eye_r_pitch_deg: eyeTurn("Right eye up (+)"),
  vergence_deg: one("Both eyes in toward the nose (+)", {
    unit: "deg",
    hard: [-20, 30],
    safe: [-10, 20],
  }),
  pupil_l: one("Left pupil. 0 pinned, 1 wide", { ...amount(), rest: 0.5 }),
  pupil_r: one("Right pupil. 0 pinned, 1 wide", { ...amount(), rest: 0.5 }),
  blink_l: one(
    "Left lids. 1 is shut. Set one side to wink",
    amount(1)
  ),
  blink_r: one(
    "Right lids. 1 is shut. Set one side to wink",
    amount(1)
  ),
  squint_l: one("Left eye narrowed", amount(1)),
  squint_r: one("Right eye narrowed", amount(1)),
  eye_boggle: one("Happy eye wobble", amount(0.6)),
});

const ear = () =>
  Schema.optionalKey(
    Schema.Struct({
      perk: one("Ear up and forward", amount(1)),
      back: one("Ear laid back", amount(1)),
      flick: one("Ear flick, either way", {
        unit: "-1..1",
        hard: [-1, 1],
      }),
      base_deg: turn("Raw turn of the ear base", 60, 12),
      mid_deg: turn("Raw turn of the middle of the ear", 60, 20),
      tip_deg: turn("Raw turn of the ear tip", 60, 25),
    })
  );

export const EarsPatch = Schema.Struct({
  both: Schema.optionalKey(
    Schema.Struct({
      perk: one("Both ears up and forward", amount(1)),
      back: one("Both ears laid back", amount(1)),
    })
  ),
  left: ear(),
  right: ear(),
});

const film = (low: number, high: number): Range => ({
  unit: "deg",
  hard: [low, high],
  safe: [0, 0],
});

const lips = (about: string, most: number) =>
  one(`${about}. Shares a mouth budget of 1`, amount(most));

export const MouthPatch = Schema.Struct({
  jaw_open: lips("Mouth open", 0.6),
  viseme_aa: lips('"Ah" mouth', 0.82),
  viseme_ee: lips('"Ee" mouth', 0.82),
  viseme_oh: lips('"Oh" mouth', 0.82),
  viseme_th: lips('"Th" mouth', 0.7),
  viseme_m: lips('"M", lips pressed', 0.85),
  viseme_b: lips('"B", lips pressed and pushed out', 0.85),
  voice_lipsync_gain: one(
    "How strongly his voice moves his mouth. 0 mutes it",
    { unit: "x", hard: [0, 2], safe: [0.5, 1.5], rest: 1 }
  ),
  jaw_deg: one("Jaw bone down", film(0, 25)),
  tongue_base_deg: pair("Tongue root, [up, to his left]", film(-30, 30)),
  tongue_mid_deg: pair("Tongue middle, [up, to his left]", film(-30, 30)),
  tongue_tip_deg: pair("Tongue tip, [up, to his left]", film(-40, 40)),
});

export const MuzzlePatch = Schema.Struct({
  pad_push: one("Whisker pads forward", amount(0.85)),
  nose_bob: one("Nose lifted", amount(0.75)),
  upper_lip_lift: one(
    "Upper lip lifted. M and B close it",
    amount(0.75)
  ),
  chin_drop: one("Chin dropped. M and B close it", amount(0.8)),
  nose_twitch: one("Size of a sniffing twitch", amount(0.6)),
});

export const ExpressionsPatch = Schema.Struct({
  smirk_l: one("Smirk on his left", amount(0.7)),
  smirk_r: one("Smirk on his right", amount(0.7)),
  sneer: one("Sneer, upper lip curled", amount(0.7)),
  cheek_puff: one(
    "Cheeks puffed. Gives way to speech",
    amount(0.7)
  ),
  lip_funnel: one(
    "Lips in a funnel. Gives way to speech",
    amount(0.7)
  ),
  bruxing: one("Happy tooth grinding. Gives way to speech", amount(0.7)),
});

const fan: Range = { unit: "0..1", hard: [-0.1, 1] };

const sweep: Range = { unit: "-1..1", hard: [-1, 1], safe: [-0.5, 1] };

export const WhiskersPatch = Schema.Struct({
  fan: one("Whiskers spread, both sides", fan),
  sweep: one("Whiskers forward, both sides", { ...sweep, safe: [0, 1] }),
  fan_l: one("Left whiskers spread", fan),
  fan_r: one("Right whiskers spread", fan),
  sweep_l: one("Left whiskers forward (+) or back", sweep),
  sweep_r: one("Right whiskers forward (+) or back", sweep),
  whisking: one("Fast exploring whisker sweep", amount(0.6)),
});

export const handPresets = [
  "relaxed",
  "open",
  "fist",
  "point",
  "peace",
  "pinch",
  "hold",
] as const;

export const handControls = [
  "curl",
  "spread",
  "thumb",
  "index",
  "middle",
  "ring",
  "pinky",
] as const;

export const armPoses = ["planted", "lifted", "talking", "waving"] as const;

const arm = (side: "left" | "right") => {

  const across = (low: number, high: number): Span =>
    side === "left" ? [low, high] : [-high, -low];

  const finger = (about: string, safe: Span = [-1, 1]) =>
    one(`${about}. -1 straight, 0 relaxed, 1 bent`, {
      unit: "-1..1",
      hard: [-1, 1],
      safe,
    });

  return Schema.optionalKey(
    Schema.Struct({
      pose: Schema.optionalKey(
        Schema.Literals(armPoses).annotate(
          choiceMeta(
            "Ready-made arm pose: planted, lifted, talking or waving",
            "planted",
            "waving"
          )
        )
      ),
      nudge_mm: place(
        "A small push on the hand, on top of a pose. Out from the body, up, toward the camera. It fades as the hand comes down",
        [0, 0, 0],
        spans(10),
        [
          [0, 5.5],
          [-3.3, 1.65],
          [0, 2.2],
        ]
      ),
      target_mm: place(
        "Where the hand goes (IK). The wrist lands there, or the pads when planted",
        [side === "left" ? 20 : -20, -15, 20],
        [across(-10, 60), [-20, 45], [-25, 50]],
        [across(12, 42), [-20, -2], [8, 24]]
      ),
      pole_deg: one(
        "Elbow swung round the arm, outward (+)",
        degrees(90, 30)
      ),
      plant: one(
        "Paw held on the desk while the body moves. Alone it is the planted pose; with a target the pads land there",
        amount(1)
      ),
      upperarm_deg: turn("Raw upper arm turn (FK)", 110, 81),
      forearm_deg: turn("Raw forearm turn (FK)", 130, 91),
      paw_deg: turn("Raw paw turn (FK). Also works with a target", 80, 69),
      curl: finger("All four fingers"),
      press: one("Pads flattened by weight", amount(1)),
      spread: one("Fingers apart (+) or together", {
        unit: "-1..1",
        hard: [-1, 1],
        safe: [-0.5, 0.7],
      }),
      thumb: finger("Thumb toward the palm", [-0.5, 1]),
      index: finger("Index finger"),
      middle: finger("Middle finger"),
      ring: finger("Ring finger"),
      pinky: finger("Little finger"),
      palm_aim: Schema.optionalKey(
        Schema.Union([
          Schema.Literals(["relaxed", "desk", "camera", "up", "inward"]),
          Schema.Struct({ euler: Vec3 }),
        ]).annotate(
          choiceMeta(
            "Which way the palm faces: relaxed, desk, camera for a wave, up, inward, or a turn in degrees",
            "relaxed",
            "camera"
          )
        )
      ),
      preset: Schema.optionalKey(
        Schema.Literals(handPresets).annotate(
          choiceMeta(
            `Ready-made hand: ${handPresets.join(", ")}`,
            "relaxed",
            "point",
            { names: handControls.map((name) => `arms.${side}.${name}`) }
          )
        )
      ),
    })
  );
};

export const ArmsPatch = Schema.Struct({
  left: arm("left"),
  right: arm("right"),
});

export const cameraPresets = [
  "desk",
  "close",
  "wide",
  "three_quarter",
  "profile",
] as const;

export const CameraPatch = Schema.Struct({
  preset: Schema.optionalKey(
    Schema.Literals(cameraPresets).annotate(
      choiceMeta(
        "Ready-made shot: desk, close or wide. three_quarter and profile are film only",
        "desk",
        "close",
        {
          names: ["pos_mm", "target_mm", "fov_deg", "zoom"].map(
            (name) => `camera.${name}`
          ),
        }
      )
    )
  ),
  pos_mm: place(
    "Where the lens is",
    [0, 30, 320],
    [
      [-600, 600],
      [-200, 400],
      [-600, 900],
    ],
    [
      [-40, 20],
      [10, 45],
      [300, 340],
    ]
  ),
  target_mm: place("What the lens points at", [0, 15, 10], spans(100), [
    [-15, 15],
    [5, 30],
    [0, 25],
  ]),
  fov_deg: one("Vertical field of view, before zoom", {
    unit: "deg",
    hard: [3, 80],
    safe: [9, 22],
    rest: 14.5,
  }),
  zoom: one("Zoom. 2 makes him twice the size", {
    unit: "x",
    hard: [0.25, 6],
    safe: [0.8, 1.5],
    rest: 1,
  }),
  dof_fstop: one("Depth of field f-stop. 0 keeps everything sharp", {
    unit: "f",
    hard: [0, 22],
  }),
  focus_mm: one("Focus distance. 0 focuses on his eyes", {
    unit: "mm",
    hard: [0, 2000],
    safe: [0, 400],
  }),
  handheld: one("Handheld drift", amount(0.3)),
});

const level: Range = { unit: "x", hard: [0, 4], safe: [0.6, 1.5], rest: 1 };

export const LightingPatch = Schema.Struct({
  key_intensity: one("Key light level", level),
  key_kelvin: one("Key light colour", {
    unit: "K",
    hard: [1800, 12_000],
    safe: [4300, 7000],
    rest: 5600,
  }),
  key_azimuth_deg: one(
    "Key light moved round him to his left (+)",
    degrees(180, 25)
  ),
  key_elevation_deg: one("Key light raised (+) or lowered", {
    unit: "deg",
    hard: [-90, 90],
    safe: [-15, 20],
  }),
  rim_intensity: one("Light from behind, through the ears", {
    unit: "x",
    hard: [0, 4],
    safe: [0, 1],
  }),
  fill_intensity: one("Room fill level", level),
  bg_mode: Schema.optionalKey(
    Schema.Literals(["room", "studio", "chroma", "transparent"]).annotate(
      choiceMeta(
        "Background: room, studio, chroma or transparent",
        "room",
        "studio"
      )
    )
  ),
});

export const propSlots = ["head_top", "paw_l", "paw_r"] as const;

export const PropSlot = Schema.Literals(propSlots);

export const PropName = Schema.String.check(
  Schema.isPattern(/^(?!.*\.\.)[A-Za-z0-9._-]{1,64}$/u)
);

const prop = (where: string, slot: (typeof propSlots)[number]) =>
  Schema.optionalKey(
    PropName.annotate(
      choiceMeta(`Prop ${where}, by wardrobe id`, null, "crown.circuit", {
        names: [`stage.${slot}`],
      })
    )
  );

export const StagePatch = Schema.Struct({
  equip: Schema.optionalKey(
    Schema.Struct({
      head_top: prop("on his head", "head_top"),
      paw_l: prop("in his left paw", "paw_l"),
      paw_r: prop("in his right paw", "paw_r"),
    })
  ),
  unequip: Schema.optionalKey(
    Schema.Array(PropSlot).annotate(
      choiceMeta(`Take props off: ${propSlots.join(", ")}`, [], ["head_top"], {
        names: propSlots.map((slot) => `stage.${slot}`),
      })
    )
  ),
  ots_graphic: Schema.optionalKey(
    Schema.Union([
      Schema.Literal("hide"),
      Schema.Struct({
        show: Schema.Struct({
          id: PropName,
          side: Schema.optionalKey(Schema.Literals(["right", "left"])),
        }),
      }),
    ]).annotate(
      choiceMeta("Over-the-shoulder card, or hide it", "hide", {
        show: { id: "bargain_bin", side: "right" },
      })
    )
  ),
});

export const PuppetPatch = Schema.Struct({
  body: Schema.optionalKey(BodyPatch),
  eyes: Schema.optionalKey(EyesPatch),
  ears: Schema.optionalKey(EarsPatch),
  mouth: Schema.optionalKey(MouthPatch),
  muzzle: Schema.optionalKey(MuzzlePatch),
  expressions: Schema.optionalKey(ExpressionsPatch),
  whiskers: Schema.optionalKey(WhiskersPatch),
  arms: Schema.optionalKey(ArmsPatch),
  camera: Schema.optionalKey(CameraPatch),
  lighting: Schema.optionalKey(LightingPatch),
  stage: Schema.optionalKey(StagePatch),
});

export const Blend = Schema.Literals(["override", "additive"]).annotate({
  description:
    "override takes the control (default). additive adds to whatever is underneath.",
});

export const LayerMode = Schema.Literals(["override", "additive", "release"]);

const Millis = Schema.Int.check(
  Schema.isBetween({ minimum: 0, maximum: 3_600_000 })
);

export const EaseMs = Millis.annotate({
  description:
    "How long the move takes in ms. Default 180, 0 snaps. On air at least 60, and only the eyes may snap in. A hand takes its own time: 267 into lifted or talking, 433 into waving, 467 onto the desk.",
});

export const TtlMs = Millis.annotate({
  description:
    "Let go by itself after this many ms. On air it's 8000 if left out, 60000 at most.",
});

export const defaultPriority = 50;

export const Priority = Schema.Int.check(
  Schema.isBetween({ minimum: 0, maximum: 100 })
).annotate({
  description: `0 to 100, default ${defaultPriority}. The highest hold on a control shows, and the one under it comes back when it goes. An older ratcam ignores it and says so in notes.`,
});

export const LiveFlag = Schema.Boolean.annotate({
  description:
    "Fast in-memory drag: moves at once, isn't logged, and lets go 2 s after the last call.",
});

export const Revision = Schema.Natural.annotate({
  description:
    "Only if the puppet is still at this revision. A mismatch changes nothing.",
});

export const OverrideLipsync = Schema.Boolean.annotate({
  description:
    "Take the mouth off his voice, for the ttl or 3000 ms, 10000 at most. Without it a mouth change is refused while he talks.",
});

export const AllowProgramChange = Schema.Boolean.annotate({
  description:
    "Change the camera, light, props, outfit or graphics while on air. Only when the producer asked for it.",
});

export const PuppetSet = Schema.Struct({
  patch: PuppetPatch,
  mode: Schema.optionalKey(LayerMode),
  ease_ms: Schema.optionalKey(EaseMs),
  ttl_ms: Schema.optionalKey(TtlMs),
  live: Schema.optionalKey(LiveFlag),
  if_revision: Schema.optionalKey(Revision),
  override_lipsync: Schema.optionalKey(OverrideLipsync),
  allow_program_change: Schema.optionalKey(AllowProgramChange),
});

export const PuppetSetRequest = Schema.Struct({
  ...PuppetSet.fields,
  priority: Schema.optionalKey(Priority),
});

export const ControlNames = Schema.Array(
  Schema.String.check(Schema.isNonEmpty())
).check(Schema.isMaxLength(256));

export const PuppetStep = Schema.Struct({
  at_ms: Millis,
  ease_ms: Schema.optionalKey(EaseMs),
  mode: Schema.optionalKey(LayerMode),
  patch: Schema.optionalKey(PuppetPatch),
  release: Schema.optionalKey(ControlNames),
  ttl_ms: Schema.optionalKey(TtlMs),
});

export const maxSteps = 128;

export const PuppetChoreography = Schema.Struct({
  steps: Schema.Array(PuppetStep).check(
    Schema.isMinLength(1),
    Schema.isMaxLength(maxSteps + 1)
  ),
  hold: Schema.optionalKey(Schema.Boolean),
  priority: Schema.optionalKey(Priority),
  if_revision: Schema.optionalKey(Revision),
  override_lipsync: Schema.optionalKey(OverrideLipsync),
  allow_program_change: Schema.optionalKey(AllowProgramChange),
});

export const PuppetRelease = Schema.Struct({
  controls: Schema.optionalKey(ControlNames),
  ease_ms: Schema.optionalKey(EaseMs),
});

export const PuppetReset = Schema.Struct({
  ease_ms: Schema.optionalKey(
    Millis.annotate({
      description:
        "Default 180, as release. 0 is at once off air. On air it takes at least 60, and a hand 467.",
    })
  ),
});

export const PuppetStateQuery = Schema.Struct({
  pose: Schema.optionalKey(Schema.Boolean),
  ahead_ms: Schema.optionalKey(
    Schema.Int.check(Schema.isBetween({ minimum: 0, maximum: 10_000 }))
  ),
});

export const Server = Schema.Literals(["puppet", "legacy"]).annotate({
  description:
    "puppet reports its controls. legacy uses the public command catalogue.",
});

const Names = Schema.Array(Schema.String);

export const Readiness = Schema.Literals([
  "works_today",
  "needs_wiring",
  "needs_new_art",
]).annotate({
  description:
    "Readiness reported by the running program.",
});

export type Readiness = typeof Readiness.Type;

export const Waiting = Schema.Struct({
  control: Schema.String,
  status: Readiness,
});

export const Clamped = Schema.Struct({
  control: Schema.String,
  asked: Schema.Finite,
  used: Schema.Finite,
});

export const Ack = Schema.Struct({
  revision: Schema.NullOr(Schema.Natural),
  controls: Names,
  clamped: Schema.Array(Clamped),
  not_drawn: Schema.Array(Waiting).annotate({
    description:
      "Controls that were taken but don't show, and what each waits for. On air that is every one that isn't works_today.",
  }),
  settles_ms: Schema.Finite,
  ends_ms: Schema.NullOr(Schema.Finite),
  on_air: Schema.Boolean,
  notes: Names,
  drawn: Schema.Boolean.annotate({
    description:
      "False when no running renderer draws this pose, so nothing on screen moved.",
  }),
});

export const Receipt = Schema.Struct({
  server: Server,
  ...Ack.fields,
  unsupported: Names,
});

export const Held = Schema.Struct({
  control: Schema.String,
  mode: LayerMode,
  priority: Schema.optionalKey(Schema.Finite),
  value: Schema.String,
  weight: Schema.Finite,
  ends_ms: Schema.NullOr(Schema.Finite),
  by_script: Schema.Boolean,
});

export const ScriptState = Schema.Struct({
  steps: Schema.Natural,
  next: Schema.Natural,
  elapsed_ms: Schema.Finite,
  ends_ms: Schema.Finite,
});

export const WireState = Schema.Struct({
  revision: Schema.NullOr(Schema.Natural),
  clock_ms: Schema.Finite,
  on_air: Schema.Boolean,
  voice: Schema.Boolean.annotate({
    description:
      "He is talking, or stopped a moment ago. His voice has the mouth.",
  }),
  panic_ms: Schema.Finite.annotate({
    description: "How long a panic reset still refuses new holds.",
  }),
  held: Schema.Array(Held),
  script: Schema.NullOr(ScriptState),
  rig: Schema.Boolean,
  drawn: Schema.Boolean,
  pose: Schema.optionalKey(Schema.NullOr(Schema.Json)),
});

export const PuppetState = Schema.Struct({
  server: Server,
  ...WireState.fields,
});

export const LiveStatus = Schema.Struct({
  running: Schema.Boolean,
  on_air: Schema.Boolean.annotate({
    description: "A running camera counts as watched.",
  }),
  viewers: Schema.Natural,
  fps: Schema.Finite,
  fps_target: Schema.Finite,
  width: Schema.Natural,
  height: Schema.Natural,
  voice: Schema.Boolean,
  voice_level: Schema.Finite,
  idle: Schema.Boolean,
  acting: Schema.Boolean,
});
