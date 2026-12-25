import { Effect, Predicate, Schema } from "effect";

import {
  InvalidPose,
  LipsyncGuarded,
  OnAirGuarded,
  PanicHold,
  RatcamRejected,
  RevisionConflict,
} from "../../src/errors.js";
import type { RatcamFailure } from "../../src/errors.js";
import type { FakeRat } from "../../src/fake.js";
import {
  Batch,
  FitEquip,
  FitUnequip,
  LiveSet,
  OutfitLoad,
} from "../../src/live.js";
import {
  PuppetChoreography,
  PuppetRelease,
  PuppetReset,
  PuppetSetRequest,
  PuppetStateQuery,
} from "../../src/puppet.js";
import { CommandFailed } from "./td-server.js";
import type { Handler } from "./td-server.js";

const strict = { onExcessProperty: "error" } as const;

const failed = (code: string, message: string, hint?: string) =>
  new CommandFailed({
    code,
    message,
    ...(hint === undefined ? {} : { hint }),
  });

const asCommandError = (error: RatcamFailure) => {
  const { message } = error;

  if (Schema.is(RevisionConflict)(error)) {
    return failed("conflict", message);
  }

  if (Schema.is(LipsyncGuarded)(error)) {
    return failed("locked", message, "or send override_lipsync: true");
  }

  if (Schema.is(OnAirGuarded)(error)) {
    return failed("locked", message, "send allow_program_change: true");
  }

  if (Schema.is(PanicHold)(error)) {
    return failed("locked", "a panic reset was just pressed", "wait");
  }

  if (Schema.is(InvalidPose)(error)) {
    return failed("invalid_params", message);
  }

  return Schema.is(RatcamRejected)(error)
    ? failed(error.code, message, error.hint)
    : failed("failed", message);
};

export const unknownCommand = (method: string) =>
  failed("unknown_command", `no command ${method}`, "ratcam commands list");

export const puppetHandler = (fake: FakeRat): Handler => {
  const { driver } = fake;

  const route =
    <A>(
      schema: Schema.Codec<A, unknown>,
      run: (input: A) => Effect.Effect<unknown, RatcamFailure>
    ) =>
    (params: Schema.Json) =>
      Schema.decodeEffect(
        schema,
        strict
      )(params).pipe(
        Effect.mapError(({ message }) => failed("invalid_params", message)),
        Effect.flatMap((input) =>
          run(input).pipe(Effect.mapError(asCommandError))
        )
      );

  const none = Schema.Struct({});

  const wear = ({
    worn,
    removed,
  }: {
    readonly worn: readonly string[];
    readonly removed: readonly string[];
  }) => ({ worn: worn.map((id) => ({ id, locked: false })), removed });

  const liveStatus = Effect.map(driver.status, (status) => ({
    idle: status.idle,
    acting: status.acting,
    voice: status.voice_level,
    stats: {
      running: status.running,
      width: status.width,
      height: status.height,
      fps_target: status.fps_target,
      fps: status.fps,
      clients: status.viewers,
      mouth: status.voice_level,
    },
  }));

  const routes = new Map<
    string,
    (params: Schema.Json) => Effect.Effect<unknown, CommandFailed>
  >([
    ["puppet.schema", route(none, () => driver.schema)],
    ["puppet.state", route(PuppetStateQuery, driver.state)],
    ["puppet.set", route(PuppetSetRequest, driver.set)],
    ["puppet.release", route(PuppetRelease, driver.release)],
    ["puppet.reset", route(PuppetReset, driver.reset)],
    ["puppet.panic_reset", route(none, () => driver.panicReset)],
    ["puppet.choreograph", route(PuppetChoreography, driver.choreograph)],
    ["live.status", route(none, () => liveStatus)],
    [
      "live.set",
      route(LiveSet, (input) =>
        Effect.andThen(driver.liveSet(input), liveStatus)
      ),
    ],
    [
      "fit.equip",
      route(FitEquip, (input) => Effect.map(driver.equip(input), wear)),
    ],
    [
      "fit.unequip",
      route(FitUnequip, (input) => Effect.map(driver.unequip(input), wear)),
    ],
    [
      "outfit.load",
      route(OutfitLoad, (input) => Effect.map(driver.outfit(input), wear)),
    ],
    ["batch", route(Batch, driver.batch)],
  ]);

  return (method, params) =>
    routes.get(method)?.(params) ?? Effect.fail(unknownCommand(method));
};

const eyeContact = {
  head_yaw: 0,
  head_pitch: 0,
  head_roll: 0,
  gaze_yaw: 0,
  gaze_pitch: 0,
  head_follow: 0.3,
  lids: 0.12,
  ear_rotate: 0.35,
  ear_flatten: 0,
  whisker_sweep: 0,
  whisker_fan: 0.5,
  whisking: 0,
  nose_twitch: 0.25,
  jaw_open: 0,
  bruxing: 0,
  eye_boggle: 0,
  cheek_puff: 0,
  auto_blink: true,
};

type Rig = Record<string, number | boolean>;

const Fields = Schema.Record(Schema.String, Schema.Json);

const decodeFields = Schema.decodeUnknownEffect(Fields);

const decodeRig = Schema.decodeUnknownEffect(
  Schema.Record(Schema.String, Schema.Union([Schema.Finite, Schema.Boolean]))
);

const decodeBatch = Schema.decodeUnknownEffect(
  Schema.Struct({
    commands: Schema.Array(
      Schema.Struct({ command: Schema.String, params: Schema.Json })
    ),
  })
);

const asBadParams = ({ message }: Schema.SchemaError) =>
  failed("invalid_params", message);

export const makeLegacyRat = ({ running = false, mouth = 0 } = {}) => {
  let rig: Rig = { ...eyeContact };
  let preset: string | null = "eye-contact";
  let worn: readonly string[] = [];
  let cues: Schema.Json = [];
  const calls: string[] = [];

  const setRig = Effect.fnUntraced(function* setRig(params: Schema.Json) {
    const { relative = false, ...fields } = yield* decodeRig(params).pipe(
      Effect.mapError(asBadParams)
    );

    const unknown = Object.keys(fields).filter((key) => !(key in eyeContact));

    if (unknown.length > 0) {
      return yield* failed(
        "invalid_params",
        `rig.set: unknown field \`${unknown.join(", ")}\``,
        "ratcam commands describe rig.set"
      );
    }

    for (const [key, value] of Object.entries(fields)) {
      const before = rig[key];

      rig = {
        ...rig,
        [key]:
          relative === true &&
          Predicate.isNumber(value) &&
          Predicate.isNumber(before)
            ? before + value
            : value,
      };
    }

    preset = null;

    return rig;
  });

  const one = Effect.fnUntraced(function* one(
    method: string,
    params: Schema.Json
  ): Effect.fn.Return<unknown, CommandFailed> {
    calls.push(method);

    const fields = yield* decodeFields(params).pipe(
      Effect.mapError(asBadParams)
    );

    switch (method) {
      case "rig.get": {
        return { rig, pose: {}, time: 0 };
      }

      case "rig.set": {
        return yield* setRig(params);
      }

      case "state.dump": {
        return { rig, preset, worn, performance: { playing: Array.isArray(cues) && cues.length > 0 } };
      }

      case "expression.list": {
        return [
          { id: "neutral", rig: { ...eyeContact, ear_rotate: 0.2 } },
          { id: "eye-contact", rig: eyeContact },
        ];
      }

      case "rig.reset": {
        rig = { ...eyeContact, ear_rotate: 0.2 };
        preset = "neutral";

        return rig;
      }

      case "expression.apply": {
        rig = { ...eyeContact };
        preset = String(fields["preset"]);

        return rig;
      }

      case "performance.stop": {
        cues = [];

        return { time: 0 };
      }

      case "gaze.target":
      case "gesture.play":
      case "gesture.release": {
        return true;
      }

      case "live.set": {
        return { idle: true, voice: 0 };
      }

      case "performance.play": {
        cues = fields["cues"] ?? [];

        return { playing: true };
      }

      case "fit.equip": {
        worn = [...worn, String(fields["id"])];

        return { worn: worn.map((id) => ({ id })), removed: [] };
      }

      case "live.status": {
        return {
          idle: true,
          acting: true,
          voice: 0.7,
          stats: {
            running,
            width: 1280,
            height: 720,
            fps_target: 30,
            fps: 29.9,
            clients: 0,
            mouth,
          },
        };
      }

      default: {
        return yield* unknownCommand(method);
      }
    }
  });

  const handler: Handler = (method, params) => {
    if (method !== "batch") {
      return one(method, params);
    }

    const saved = { rig, preset, worn };

    return decodeBatch(params).pipe(
      Effect.mapError(asBadParams),
      Effect.flatMap(({ commands }) =>
        Effect.forEach(commands, (item) => one(item.command, item.params))
      ),
      Effect.map((results) => ({ results })),
      Effect.tapError(() =>
        Effect.sync(() => {
          ({ rig, preset, worn } = saved);
        })
      )
    );
  };

  return {
    handler,
    calls,
    look: Effect.sync(() => ({ rig, preset, worn, cues })),
  };
};
