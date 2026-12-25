import {
  AuthorizationDenied,
  Authorize,
} from "@rat-stack/capability/authorize";
import type { AuthorizationRequest } from "@rat-stack/capability/authorize";
import { Context, Effect, Layer, Predicate, Schema } from "effect";

import { performerSettings } from "./live.js";
import { RatcamDriver } from "./driver.js";
import { LipsyncGuarded, NotClearedForAir, OnAirGuarded } from "./errors.js";

export const MethodSafety = Schema.Struct({
  method: Schema.String,
  effect: Schema.Literals(["read", "live", "edit", "files"]),
  onAir: Schema.Literals(["safe", "guarded", "blocked"]),
  why: Schema.String,
});

type SafetyRow = typeof MethodSafety.Type;

const rows = (
  effect: SafetyRow["effect"],
  onAir: SafetyRow["onAir"],
  why: string,
  methods: readonly string[]
): readonly SafetyRow[] =>
  methods.map((method) => ({ method, effect, onAir, why }));

export const methodSafety: readonly SafetyRow[] = [
  ...rows("read", "safe", "Changes nothing viewers see.", [
    "puppet.schema",
    "puppet.state",
    "live.status",
    "fits.list",
    "character.list",
    "rig.inspect",
  ]),
  ...rows("files", "safe", "Writes a still in the configured folder.", ["snapshot.render"]),
  ...rows("live", "blocked", "Only the call monitor controls the booth.", [
    "live.call", "booth.open", "booth.beat", "booth.cue", "booth.end",
  ]),
  ...rows("read", "safe", "Reads the shot journal.", ["booth.status"]),
  ...rows("edit", "guarded", "Only off air.", ["rig.set"]),
  ...rows("live", "safe", "Always allowed. It only lets go.", [
    "puppet.release",
    "puppet.reset",
    "puppet.panic_reset",
    "gesture.release",
  ]),
  ...rows(
    "live",
    "safe",
    "Stays in the on-air range and lets go by itself. His mouth, the programme and server-restricted controls are guarded.",
    ["puppet.set", "puppet.choreograph"]
  ),
  ...rows("live", "safe", "Authored moves inside his range.", [
    "gesture.play",
    "gaze.target",
  ]),
  ...rows("live", "safe", "Lip-sync and picture settings are guarded.", [
    "live.set",
  ]),
  ...rows("live", "guarded", "Snaps his whole face. eye-contact is safe.", [
    "expression.apply",
  ]),
  ...rows("edit", "guarded", "Viewers would see his outfit pop.", [
    "fit.equip",
    "fit.unequip",
    "outfit.load",
  ]),
  ...rows("edit", "guarded", "Guarded when a command inside it is.", ["batch"]),
  ...rows("edit", "blocked", "Swaps him for another character.", [
    "character.load",
  ]),
  ...rows("edit", "blocked", "Snaps his pose or drops the acting layer.", [
    "rig.reset",
    "emotion.set",
    "time.set",
    "history.undo",
    "history.redo",
    "performance.play",
    "performance.stop",
  ]),
  ...rows("edit", "blocked", "Changes the editor or his outfit at random.", [
    "display.set",
    "camera.view",
    "fit.lock",
    "fit.randomize",
    "fit.clear",
  ]),
  ...rows("files", "blocked", "Reads or writes the data folder.", [
    "data.init",
    "outfit.save",
    "window.capture",
  ]),
  ...rows("live", "blocked", "Belongs to the audio bridge.", [
    "live.voice",
    "live.listen",
  ]),
];

export const AirMode = Schema.Literals(["live", "studio"]).annotate({
  description:
    "studio is for film and offline work on a running camera. Only the host can set it.",
});

export type AirMode = typeof AirMode.Type;

export const CurrentAirMode = Context.Reference<AirMode>(
  "@rat-stack/ratcam/safety/CurrentAirMode",
  { defaultValue: () => "live" }
);

export interface GuardRequest {
  readonly names?: readonly string[];
  readonly speech?: readonly string[];
  readonly program?: readonly string[];
  readonly allowProgramChange?: boolean | undefined;
}

export const guard = Effect.fn("Ratcam.guard")(function* guard({
  names = [],
  speech = [],
  program = [],
  allowProgramChange = false,
}: GuardRequest) {
  const mode = yield* CurrentAirMode;

  const driver = yield* RatcamDriver;
  const denied = mode === "studio" || !names.length
    ? undefined
    : (yield* driver.schema).policy?.not_cleared_for_air;
  const uncleared = names.filter(name => denied?.includes(name));

  const watched = allowProgramChange ? [] : program;

  if (uncleared.length + speech.length + watched.length === 0) {
    return yield* Effect.void;
  }

  const { on_air: onAir, voice } = yield* driver.state({});

  if (onAir && uncleared.length > 0) {
    return yield* NotClearedForAir.on([...new Set(uncleared)]);
  }

  if (voice && speech.length > 0) {
    return yield* LipsyncGuarded.on([...new Set(speech)]);
  }

  if (onAir && watched.length > 0) {
    return yield* OnAirGuarded.on([...new Set(watched)]);
  }

  return yield* Effect.void;
});

export const Grant = Schema.Literals([
  "observe",
  "perform",
  "produce",
]).annotate({
  description:
    "observe reads. perform moves the rat: body, face, eyes, voice-driven mouth, gestures and performances. Clothes, props, camera, lights, background and green screen require produce, on air or off. Emergency exception: panicReset clears all holds, including the scene, for perform and produce only.",
});

export type Grant = typeof Grant.Type;

const actionsOf: Readonly<Record<Grant, readonly string[]>> = {
  observe: ["ratcam.read"],
  perform: ["ratcam.read", "ratcam.live"],
  produce: ["ratcam.read", "ratcam.live", "ratcam.edit"],
};

const producerFlags = [
  "overrideLipsync",
  "override_lipsync",
  "allowProgramChange",
  "allow_program_change",
];

// Inspect the decoded input, including nested pose beats and raw patches.
const needsProducer = (input: unknown): boolean => {
  if (Array.isArray(input)) return input.some(needsProducer);
  if (!Predicate.isObject(input)) return false;
  return Object.entries(input).some(([key, value]) => {
    if (producerFlags.includes(key)) return value === true;
    if (["stage", "lighting", "camera"].includes(key)) return true;
    if (["paths", "controls", "release"].includes(key) && Array.isArray(value)) {
      return value.some(path => typeof path === "string" && /^(?:stage|camera|lighting)(?:\.|$)/u.test(path));
    }
    return needsProducer(value);
  });
};

export const permits = (
  grant: Grant,
  { action, input, capabilityName }: Pick<AuthorizationRequest, "action" | "input" | "capabilityName">
) => {
  if (!actionsOf[grant].includes(action)) return false;
  if (grant === "produce" || action === "ratcam.read") return true;
  if (capabilityName === "ratcam_live_set") {
    return Predicate.isObject(input) && Object.entries(input).every(([key, value]) =>
      performerSettings.has(key) || (producerFlags.includes(key) && value === false)
    );
  }
  return !needsProducer(input);
};

export const CurrentGrant = Context.Reference<Grant>(
  "@rat-stack/ratcam/safety/CurrentGrant", { defaultValue: () => "perform" }
);

export const layerGrant = (grant: Grant) =>
  Layer.merge(Layer.succeed(CurrentGrant, grant), Layer.succeed(
    Authorize,
    Authorize.of({
      authorize: Effect.fn("Ratcam.authorize")(function* authorize(
        request: AuthorizationRequest
      ) {
        if (!permits(grant, request)) {
          return yield* AuthorizationDenied.refusal(request.capabilityName, "forbidden");
        }

        return yield* Effect.void;
      }),
    })
  ));
