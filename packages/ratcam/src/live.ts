import { Schema } from "effect";

import {
  PropName,
  PuppetChoreography,
  PuppetRelease,
  PuppetSet,
  Vec3,
} from "./puppet.js";

const flag = (description: string) =>
  Schema.optionalKey(Schema.Boolean.annotate({ description }));

const colour = (description: string) =>
  Schema.optionalKey(Vec3.annotate({ description }));

const actingFields = {
  idle: flag("Blinks, eye contact, look-aways and head sway."),
  acting: flag("The eye-contact acting layer."),
  look_aways: flag("Glance away from the lens now and then."),
  talking_gestures: flag("Accent stressed syllables with a paw."),
  quiet_holds: flag("Calmer secondary motion."),
  refocus: flag("Settle on a caller who starts talking again."),
  listening_blink: flag("Blink before nodding at a caller."),
  muzzle_follow: flag("Move the muzzle with speech."),
  weight_shift: flag("Settle onto one paw while listening."),
  gap_blink: flag("Blink in a break in speech."),
  ear_overlap: flag("Let the ears trail a paw beat."),
  gaze_breaks: flag("Look aside in a gap."),
  ease_nose: flag("Soften nose attacks."),
  paw_weight: flag("Plant empty paws."),
  paw_cushion: flag("Spread the pads under load."),
};

const speechFields = {
  mouth_gain: Schema.optionalKey(
    Schema.Finite.check(Schema.isBetween({ minimum: 0, maximum: 4 })).annotate({
      description: "Voice level to jaw gain, 0 to 4. 0 mutes his lip-sync.",
    })
  ),
  voice_src: Schema.optionalKey(Schema.Literals(["meter", "play"])),
  articulate: flag("Dip the mouth between syllables."),
  sound_shapes: flag("Shape speech from playback bands."),
};

const programFields = {
  close_frame: flag("Tighter face framing."),
  photo_camera: flag("Daylight camera response."),
  room_light: flag("Light him from the room."),
  face_fill: flag("Cooler facial fill."),
  soft_window: flag("Window reflection in the eyes."),
  fibre_light: flag("Light fur fibres."),
  soft_mouth: flag("Soften lip borders."),
  chroma: flag("Green background."),
  bg: colour("Flat background, each 0 to 1."),
  bg_top: colour("Background top, each 0 to 1."),
  bg_bottom: colour("Background bottom, each 0 to 1."),
};

export const LiveSet = Schema.Struct({
  ...actingFields,
  ...speechFields,
  ...programFields,
});

export const performerSettings = new Set([...Object.keys(actingFields), ...Object.keys(speechFields)]);

export const speechSettings: readonly string[] = Object.keys(speechFields);

export const programSettings: readonly string[] = Object.keys(programFields);

export const expressionPresets = [
  "neutral",
  "eye-contact",
  "thinking",
  "happy-bruxing",
  "curious-whisking",
  "ears-back-annoyed",
  "smug-crown-adjust",
] as const;

export const livePreset = "eye-contact";

export const ExpressionApply = Schema.Struct({
  preset: Schema.Literals(expressionPresets),
});

export const ViewKind = Schema.Literals(["persp", "front", "side", "top"]);

export const GazeTarget = Schema.Struct({
  view: Schema.optionalKey(
    ViewKind.annotate({
      description: "Look into this camera. persp is the program lens.",
    })
  ),
  point: Schema.optionalKey(
    Vec3.annotate({ description: "World point in the server's own units." })
  ),
});

export const gestures = ["beat", "wave"] as const;

export const GesturePlay = Schema.Struct({ name: Schema.Literals(gestures) });

export const FitEquip = Schema.Struct({
  id: PropName,
  variant: Schema.optionalKey(PropName),
});

export const FitUnequip = Schema.Struct({ id: PropName });

export const OutfitLoad = Schema.Struct({
  name: Schema.String.check(Schema.isNonEmpty(), Schema.isMaxLength(64)),
});

export const Wardrobe = Schema.Struct({
  worn: Schema.Array(Schema.String),
  removed: Schema.Array(Schema.String),
  warnings: Schema.Array(Schema.String),
});

const Pixels = Schema.Int.check(
  Schema.isBetween({ minimum: 16, maximum: 4096 })
);

export const SnapshotRequest = Schema.Struct({
  name: Schema.String.check(
    Schema.isPattern(/^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/u)
  ).annotate({
    description:
      "File name without a folder or extension. The host picks the folder.",
  }),
  view: Schema.optionalKey(ViewKind),
  width: Schema.optionalKey(Pixels),
  height: Schema.optionalKey(Pixels),
});

export const Snapshot = Schema.Struct({
  path: Schema.String,
  width: Schema.Natural,
  height: Schema.Natural,
});

const item = <const Method extends string, Params extends Schema.Top>(
  command: Method,
  params: Params
) => Schema.Struct({ command: Schema.Literal(command), params });

export const BatchCommand = Schema.Union([
  item("puppet.set", PuppetSet),
  item("puppet.release", PuppetRelease),
  item("puppet.choreograph", PuppetChoreography),
  item("live.set", LiveSet),
  item("expression.apply", ExpressionApply),
  item("gaze.target", GazeTarget),
  item("gesture.play", GesturePlay),
  item("fit.equip", FitEquip),
  item("fit.unequip", FitUnequip),
  item("outfit.load", OutfitLoad),
]);

export const Batch = Schema.Struct({
  commands: Schema.Array(BatchCommand).check(
    Schema.isMinLength(1),
    Schema.isMaxLength(32)
  ),
});

export const BatchReceipt = Schema.Struct({
  results: Schema.Array(Schema.Json),
});
