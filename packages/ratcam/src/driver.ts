import { stat } from "node:fs/promises";
import { Context, Effect, Layer, Schema } from "effect";

import { line, planTiming, type TimingInput, type TimingPlan } from "./timing.js";
import { timingCues } from "./timing-cues.js";
import { Control, controls, namesOf, patchNames, performerGroups } from "./controls.js";
import {
  BadReply,
  InvalidPose,
  LipsyncGuarded,
  OnAirGuarded,
  PanicHold,
  RatcamRejected,
  RevisionConflict,
  UnsupportedByServer,
} from "./errors.js";
import type { RatcamFailure } from "./errors.js";
import {
  addToRig,
  commandsOf,
  atRest,
  legacyHeld,
  legacyNames,
  lostOptions,
  planFlat,
  releasesGesture,
  restOf,
  rigSet,
} from "./legacy.js";
import type { LegacyCommand, LegacyRig } from "./legacy.js";
import { checkPatch, clampFlat, lastStepMs, openOut } from "./limits.js";
import { BatchReceipt, Snapshot, livePreset } from "./live.js";
import type {
  Batch,
  BatchCommand,
  ExpressionApply,
  FitEquip,
  FitUnequip,
  GazeTarget,
  GesturePlay,
  LiveSet,
  OutfitLoad,
  SnapshotRequest,
  Wardrobe,
} from "./live.js";
import { ownedBy, ttlFor } from "./policy.js";
import { Ack, Server, WireState, armPoses } from "./puppet.js";
import type {
  LiveStatus,
  PuppetChoreography,
  PuppetRelease,
  PuppetReset,
  PuppetSetRequest,
  PuppetState,
  PuppetStateQuery,
  Receipt,
} from "./puppet.js";
import { ControlReadiness, WireSchema, describeControls } from "./readiness.js";
import { commands as catalogue, RigInspectOutput, RigSetOutput } from "./generated.js";
import type { RigInspectInput, RigSetInput } from "./generated.js";
import { decodeInput } from "./client.js";
import { callRpc } from "./rpc.js";
import type { RpcOptions } from "./rpc.js";

export const SchemaReport = Schema.Struct({
  server: Server,
  surface: Schema.NullOr(Schema.Finite),
  controls: Schema.Array(
    Schema.Struct({
      ...Control.fields,
      ...ControlReadiness.fields,
    })
  ),
  arm_poses: Schema.Array(Schema.Struct({ name: Schema.Literals(armPoses), min_ease_ms: Schema.Finite })),
  policy: WireSchema.fields.policy,
});

type Call<In extends Schema.Top, Out extends Schema.Top> = (
  input: In["Type"]
) => Effect.Effect<Out["Type"], RatcamFailure>;

type Read<Out extends Schema.Top> = Effect.Effect<Out["Type"], RatcamFailure>;

export interface RatcamDriverService {
  readonly schema: Read<typeof SchemaReport>;
  readonly timingRest?: Effect.Effect<void, RatcamFailure>;
  readonly feedUrl?: Effect.Effect<string | undefined, RatcamFailure>;
  readonly timing?: Call<typeof TimingInput, typeof TimingPlan>;
  readonly refreshSchema?: Read<typeof SchemaReport>;
  readonly inspect?: Call<typeof RigInspectInput, typeof RigInspectOutput>;
  readonly rigSet?: Call<typeof RigSetInput, typeof RigSetOutput>;
  readonly state: Call<typeof PuppetStateQuery, typeof PuppetState>;
  readonly status: Read<typeof LiveStatus>;
  readonly set: Call<typeof PuppetSetRequest, typeof Receipt>;
  readonly release: Call<typeof PuppetRelease, typeof Receipt>;
  readonly choreograph: Call<typeof PuppetChoreography, typeof Receipt>;
  readonly reset: Call<typeof PuppetReset, typeof Receipt>;
  readonly panicReset: Read<typeof Receipt>;
  readonly liveSet: Call<typeof LiveSet, typeof LiveStatus>;
  readonly expression: Call<typeof ExpressionApply, typeof Schema.Void>;
  readonly gaze: Call<typeof GazeTarget, typeof Schema.Void>;
  readonly gesture: Call<typeof GesturePlay, typeof Schema.Void>;
  readonly gestureRelease: Read<typeof Schema.Void>;
  readonly equip: Call<typeof FitEquip, typeof Wardrobe>;
  readonly unequip: Call<typeof FitUnequip, typeof Wardrobe>;
  readonly outfit: Call<typeof OutfitLoad, typeof Wardrobe>;
  readonly snapshot: Call<typeof SnapshotRequest, typeof Snapshot>;
  readonly batch: Call<typeof Batch, typeof BatchReceipt>;
  readonly wait: (ms: number) => Effect.Effect<void>;
}

export class RatcamDriver extends Context.Service<
  RatcamDriver,
  RatcamDriverService
>()("@rat-stack/ratcam/driver/RatcamDriver") {}

export interface SocketDriverOptions extends RpcOptions {
  readonly snapshotDir?: string;
}

type Routine = typeof PuppetChoreography.Type;

const { drawn: _drawn, not_drawn: waiting, ...ackFields } = Ack.fields;

const WireAck = Schema.Struct({
  ...ackFields,
  not_drawn: Schema.optionalKey(waiting),
  drawn: Schema.optionalKey(Schema.Boolean),
});


const WireStatus = Schema.Struct({
  idle: Schema.Boolean,
  acting: Schema.optionalKey(Schema.Boolean),
  stats: Schema.Struct({
    running: Schema.Boolean,
    url: Schema.optionalKey(Schema.String),
    width: Schema.Natural,
    height: Schema.Natural,
    fps_target: Schema.Finite,
    fps: Schema.Finite,
    clients: Schema.Natural,
    mouth: Schema.Finite,
  }),
});

const WireWardrobe = Schema.Struct({
  worn: Schema.Array(Schema.Struct({ id: Schema.String })),
  removed: Schema.Array(Schema.String),
  warnings: Schema.optionalKey(Schema.Array(Schema.String)),
});

const Rig = Schema.Record(
  Schema.String,
  Schema.Union([Schema.Finite, Schema.Boolean])
);

const WireRig = Schema.Struct({ rig: Rig });

const WirePresets = Schema.Array(
  Schema.Struct({ id: Schema.String, rig: Rig })
);

const isPublic = (name: string): name is keyof typeof catalogue => Object.hasOwn(catalogue, name);

const toJson = Schema.decodeUnknownEffect(Schema.Json);

const decoders = {
  ack: Schema.decodeUnknownEffect(WireAck),
  state: Schema.decodeUnknownEffect(WireState),
  schema: Schema.decodeUnknownEffect(WireSchema),
  status: Schema.decodeUnknownEffect(WireStatus),
  wardrobe: Schema.decodeUnknownEffect(WireWardrobe),
  rig: Schema.decodeUnknownEffect(WireRig),
  playback: Schema.decodeUnknownEffect(Schema.Struct({
    rig: Rig,
    performance: Schema.optionalKey(Schema.NullOr(Schema.Struct({ playing: Schema.Boolean }))),
  })),
  presets: Schema.decodeUnknownEffect(WirePresets),
  snapshot: Schema.decodeUnknownEffect(Snapshot),
  batch: Schema.decodeUnknownEffect(BatchReceipt),
};

const speakingAbove = 0.04;

const isRejected = Schema.is(RatcamRejected);

const isMissingCommand = (error: RatcamFailure) =>
  isRejected(error) && error.code === "unknown_command";

const unique = (values: readonly string[]) => [...new Set(values)];

const cueAt =
  (ms: number) =>
  ({ command, params }: LegacyCommand) => ({ t: ms / 1000, command, params });

const idleCommand: LegacyCommand = {
  command: "expression.apply",
  params: { preset: livePreset },
};

const asPuppetError =
  (names: readonly string[], revision?: number) =>
  (error: RatcamFailure): RatcamFailure => {
    if (!isRejected(error)) {
      return error;
    }

    if (error.code === "conflict" && revision !== undefined) {
      return RevisionConflict.between(revision, null);
    }

    if (error.code !== "locked") {
      return error;
    }

    if (error.hint?.includes("override_lipsync") === true) {
      return LipsyncGuarded.on(ownedBy(names, "speech"));
    }

    if (error.hint?.includes("allow_program_change") === true) {
      return OnAirGuarded.on(ownedBy(names, "program"));
    }

    return /panic/iu.test(error.message)
      ? PanicHold.for("New holds wait 1.5 seconds")
      : error;
  };

export const emptyPatch = InvalidPose.because(
  [],
  "The pose is empty. It names no control, so nothing changed. Fix: add a control such as `eyes: { blinkL: 1 }`, or find one with `search`."
);

export const makeSocketDriver = ({
  endpoint,
  timeoutMs,
  snapshotDir,
}: SocketDriverOptions) => {
  // RPC sockets last one request. The Unix listener identifies the server
  // across calls, even if it restarts at the same path between two poses.
  let schemaCache: { listener: string; read: Read<typeof SchemaReport> } | undefined;
  const call = Effect.fnUntraced(function* call(
    method: string,
    params: unknown = {}
  ) {
    const json = yield* (isPublic(method)
      ? decodeInput(method, catalogue[method].contract.input, params)
      : toJson(params).pipe(Effect.orDie));

    return yield* callRpc({ endpoint, timeoutMs }, method, json).pipe(
      Effect.tapError(error => Effect.sync(() => {
        if (error._tag !== "RatcamRejected" || error.code === "locked" ||
            /not[_ -]cleared|isn't cleared/iu.test(`${error.code} ${error.message}`)) {
          schemaCache = undefined;
        }
      }))
    );
  });

  const ask = <A>(
    method: string,
    decode: (value: unknown) => Effect.Effect<A, Schema.SchemaError>,
    params: unknown = {}
  ) =>
    call(method, params).pipe(
      Effect.flatMap((value) =>
        decode(value).pipe(
          Effect.mapError((error) => BadReply.from(method, error.message))
        )
      )
    );

  const orLegacy = <A>(
    current: Effect.Effect<A, RatcamFailure>,
    legacy: Effect.Effect<A, RatcamFailure>
  ) => current.pipe(Effect.catchIf(isMissingCommand, () => legacy));

  const askAck = (method: string, params: unknown) =>
    ask(method, decoders.ack, params).pipe(
      Effect.map((ack): typeof Receipt.Type => ({
        server: "puppet",
        ...ack,
        not_drawn: ack.not_drawn ?? [],
        drawn: ack.drawn ?? true,
        unsupported: [],
      }))
    );

  const runBatch = Effect.fnUntraced(function* runBatch(
    commands: readonly LegacyCommand[]
  ) {
    return yield* ask("batch", decoders.batch, { commands });
  });

  const status = Effect.fn("Ratcam.status")(function* status() {
    const { idle, acting, stats } = yield* ask("live.status", decoders.status);
    const voice = stats.running && stats.mouth > speakingAbove;

    return {
      running: stats.running,
      on_air: stats.running,
      viewers: stats.clients,
      fps: stats.fps,
      fps_target: stats.fps_target,
      width: stats.width,
      height: stats.height,
      voice,
      voice_level: voice ? stats.mouth : 0,
      idle,
      acting: acting ?? true,
    };
  });

  const idleRig = Effect.fnUntraced(function* idleRig() {
    const presets = yield* ask("expression.list", decoders.presets);

    return presets.find(({ id }) => id === livePreset)?.rig ?? {};
  });

  const legacyReceipt = (
    receipt: Partial<typeof Receipt.Type> & { readonly drawn: boolean }
  ): typeof Receipt.Type => ({
    server: "legacy",
    revision: null,
    controls: [],
    clamped: [],
    not_drawn: [],
    settles_ms: 0,
    ends_ms: null,
    on_air: receipt.drawn,
    notes: [],
    unsupported: [],
    ...receipt,
  });

  const refuseLegacy = Effect.fnUntraced(function* refuseLegacy(
    names: readonly string[],
    {
      if_revision: revision,
      override_lipsync: takesVoice = false,
      allow_program_change: program = false,
    }: Partial<typeof PuppetSetRequest.Type>
  ) {
    if (revision !== undefined) {
      return yield* UnsupportedByServer.of(["if_revision"]);
    }

    const live = yield* status();
    const speech = ownedBy(names, "speech");
    const guarded = ownedBy(names, "program");

    if (live.voice && !takesVoice && speech.length > 0) {
      return yield* LipsyncGuarded.on(speech);
    }

    if (live.on_air && !program && guarded.length > 0) {
      return yield* OnAirGuarded.on(guarded);
    }

    return { ...live, overVoice: takesVoice && speech.length > 0 };
  });

  const releaseGesture = call("gesture.release").pipe(
    Effect.catchTag("RatcamRejected", () => Effect.void)
  );

  const allActing = (names: readonly string[]) =>
    names.includes("all") || performerGroups.every(group => names.includes(group));

  const goIdle = Effect.fnUntraced(function* goIdle(
    extra: readonly LegacyCommand[] = []
  ) {
    const { running } = yield* status();

    yield* runBatch([
      { command: "performance.stop", params: {} },
      { command: "rig.reset", params: {} },
      idleCommand,
      ...extra,
    ]);

    yield* releaseGesture;

    return legacyReceipt({
      drawn: running,
      controls: [...legacyNames].filter(
        (name) => !name.startsWith("stage") && !name.startsWith("lighting")
      ),
    });
  });

  const legacyRelease = Effect.fn("Ratcam.legacyRelease")(
    function* legacyRelease({
      controls: names,
    }: typeof PuppetRelease.Type): Effect.fn.Return<
      typeof Receipt.Type,
      RatcamFailure
    > {
      if (names?.length === 0) return yield* InvalidPose.because([], "No controls selected. Name a control or omit controls for all.");
      if (names === undefined || allActing(names)) {
        return yield* goIdle();
      }

      const [idle, { running }, { rig, performance }] = yield* Effect.all(
        [idleRig(), status(), ask("state.dump", decoders.playback)], { concurrency: 3 }
      );

      const rest = restOf(names, idle);
      const unsupported = names.filter(name => /^(stage|camera|lighting)(\.|$)/u.test(name));
      if (unsupported.length === names.length) return yield* UnsupportedByServer.of(unsupported);

      // Named releases must not stop a different caller's queued beats.
      if (releasesGesture(names)) yield* releaseGesture;
      if (Object.keys(rest).length > 0) {
        yield* runBatch(!performance?.playing && atRest({ ...rig, ...rest }, idle) ? [idleCommand] : rigSet(rest));
      }

      return legacyReceipt({
        drawn: running,
        controls: names.filter(name => legacyNames.has(name) && !unsupported.includes(name)),
        unsupported,
      });
    }
  );

  const legacySet = Effect.fn("Ratcam.legacySet")(function* legacySet(
    input: typeof PuppetSetRequest.Type
  ): Effect.fn.Return<typeof Receipt.Type, RatcamFailure> {
    const names = patchNames(input.patch);

    if (input.mode === "release") {
      return yield* legacyRelease({ controls: names });
    }

    const live = yield* refuseLegacy(names, input);
    const patch = yield* openOut(input.patch);
    const absolute = input.mode === "additive"
      ? addToRig(patch, (yield* ask("rig.get", decoders.rig)).rig)
      : patch;
    const { flat, clamped } = clampFlat(absolute, { onAir: live.on_air, additive: false });
    const plan = planFlat(flat);

    if (plan.applied.length === 0) {
      return yield* UnsupportedByServer.of(plan.unsupported);
    }

    const { ttl, notes } = ttlFor({
      asked: input.ttl_ms,
      drag: input.live ?? false,
      onAir: live.on_air,
      overVoice: live.overVoice,
    });

    const scene = plan.applied.filter(name => /^(stage|lighting)\./u.test(name));
    const timed = ttl !== undefined && scene.length < plan.applied.length;

    const undo: LegacyCommand[] = timed
      ? [
          {
            command: "performance.play",
            params: {
              cues: [cueAt(ttl)(idleCommand)],
            },
          },
        ]
      : [];

    yield* runBatch([...commandsOf(plan), ...undo]);

    return legacyReceipt({
      drawn: live.running,
      controls: plan.applied,
      clamped,
      ends_ms: timed ? ttl : null,
      notes: [
        ...plan.notes, ...lostOptions(input),
        ...(timed ? [...notes, "One queue: a short pose can end a longer pose or routine early. All poses return to idle together."] : []),
        ...(scene.length ? ["Scene changes persist until changed; the timer does not undo them."] : []),
      ],
      unsupported: plan.unsupported,
    });
  });

  const set = Effect.fn("Ratcam.set")(function* set(
    asked: typeof PuppetSetRequest.Type
  ) {
    const names = patchNames(asked.patch);

    if (names.length === 0) {
      return yield* emptyPatch;
    }

    yield* checkPatch(asked.patch);

    return yield* orLegacy(
      askAck("puppet.set", asked).pipe(
        Effect.mapError(asPuppetError(names, asked.if_revision))
      ),
      legacySet(asked)
    );
  });

  const legacyStep = Effect.fnUntraced(function* legacyStep(
    step: Routine["steps"][number],
    idle: LegacyRig,
    onAir: boolean
  ) {
    const { at_ms: at, patch = {}, release = [], ttl_ms: ttl } = step;
    const names = patchNames(patch);
    const letGo = step.mode === "release" ? [...release, ...names] : release;

    const rest: readonly LegacyCommand[] = allActing(letGo)
      ? [{ command: "rig.reset", params: {} }, idleCommand]
      : [
          ...rigSet(restOf(letGo, idle)),
          ...(releasesGesture(letGo)
            ? [{ command: "gesture.release" as const, params: {} }]
            : []),
        ];

    const start = rest.map(cueAt(at));

    if (step.mode === "release" || names.length === 0) {
      return { cues: start, plan: undefined };
    }

    // Future rig values aren't available when scheduling a legacy routine.
    if (step.mode === "additive") {
      return yield* InvalidPose.because(names, "This ratcam cannot safely add a future beat. Fix: use an absolute pose.");
    }
    const opened = yield* openOut(patch);
    const plan = planFlat(clampFlat(opened, { onAir, additive: false }).flat);
    const undo = ttl === undefined ? [] : rigSet(restOf(names, idle)).map(cueAt(at + ttl));

    return {
      cues: [...start, ...commandsOf(plan).map(cueAt(at)), ...undo],
      plan,
    };
  });

  const legacyChoreograph = Effect.fn("Ratcam.legacyChoreograph")(
    function* legacyChoreograph(
      routine: Routine
    ): Effect.fn.Return<typeof Receipt.Type, RatcamFailure> {
      const names = unique(
        routine.steps.flatMap(({ patch }) => patchNames(patch))
      );

      const live = yield* refuseLegacy(names, routine);
      const idle = yield* idleRig();

      const steps = yield* Effect.forEach(routine.steps, (step) =>
        legacyStep(step, idle, live.on_air)
      );

      const plans = steps.flatMap(({ plan }) =>
        plan === undefined ? [] : [plan]
      );

      const applied = unique(plans.flatMap((plan) => plan.applied));
      const unsupported = unique(plans.flatMap((plan) => plan.unsupported));

      const cues = steps.flatMap(step => step.cues);
      if (cues.length === 0) {
        return yield* UnsupportedByServer.of([...unsupported, ...routine.steps.flatMap(step => step.release ?? [])]);
      }

      const length = lastStepMs(routine);
      const home = routine.hold === true ? [] : [cueAt(length)(idleCommand)];

      yield* call("performance.play", {
        cues: [...cues, ...home],
        looped: false,
      });

      return legacyReceipt({
        drawn: live.running,
        controls: applied,
        settles_ms: length,
        ends_ms: routine.hold === true ? null : length,
        notes: unique([
          ...plans.flatMap((plan) => plan.notes),
          ...lostOptions({ ease_ms: 1 }),
        ]),
        unsupported,
      });
    }
  );

  const prepareRoutine = Effect.fnUntraced(function* prepareRoutine(
    routine: Routine
  ) {
    yield* Effect.forEach(
      routine.steps,
      ({ patch = {} }) => checkPatch(patch),
      {
        discard: true,
      }
    );

    return routine;
  });

  const choreograph = Effect.fn("Ratcam.choreograph")(function* choreograph(
    input: Routine
  ) {
    const routine = yield* prepareRoutine(input);
    const names = routine.steps.flatMap(({ patch }) => patchNames(patch));

    return yield* orLegacy(
      askAck("puppet.choreograph", routine).pipe(
        Effect.mapError(asPuppetError(names, routine.if_revision))
      ),
      legacyChoreograph(routine)
    );
  });

  const legacyState = Effect.fn("Ratcam.legacyState")(function* legacyState() {
    const [{ rig }, live, idle] = yield* Effect.all(
      [ask("rig.get", decoders.rig), status(), idleRig()],
      { concurrency: 3 }
    );

    return {
      server: "legacy" as const,
      revision: null,
      clock_ms: 0,
      on_air: live.on_air,
      voice: live.voice,
      panic_ms: 0,
      held: legacyHeld(rig, idle),
      script: null,
      rig: true,
      drawn: live.running,
    };
  });

  const state = Effect.fn("Ratcam.state")(
    (query: typeof PuppetStateQuery.Type) =>
      orLegacy<typeof PuppetState.Type>(
        Effect.map(ask("puppet.state", decoders.state, query), (wire) => ({
          server: "puppet",
          ...wire,
        })),
        legacyState()
      )
  );


  const wardrobe = (method: string, params: unknown) =>
    ask(method, decoders.wardrobe, params).pipe(
      Effect.map(({ worn, removed, warnings }) => ({
        worn: worn.map(({ id }) => id),
        removed,
        warnings: warnings ?? [],
      }))
    );

  const prepareCommand = Effect.fnUntraced(function* prepareCommand(
    item: typeof BatchCommand.Type
  ): Effect.fn.Return<typeof BatchCommand.Type, RatcamFailure> {
    if (item.command === "puppet.set") {
      yield* checkPatch(item.params.patch);

      return item;
    }

    if (item.command === "puppet.choreograph") {
      const params = yield* prepareRoutine(item.params);

      return { command: item.command, params };
    }

    return item;
  });

  const batch = Effect.fn("Ratcam.batch")(function* batch({
    commands,
  }: typeof Batch.Type) {
    const prepared = yield* Effect.forEach(commands, prepareCommand);

    const names = commands.flatMap((item) => {
      if (item.command === "puppet.choreograph") {
        return item.params.steps.flatMap(({ patch }) => patchNames(patch));
      }

      return item.command === "puppet.set" ? patchNames(item.params.patch) : [];
    });

    const newer = unique(
      commands
        .map(({ command }) => command)
        .filter((command) => command.startsWith("puppet."))
    );

    return yield* ask("batch", decoders.batch, { commands: prepared }).pipe(
      Effect.mapError((error) =>
        isMissingCommand(error) && newer.length > 0
          ? UnsupportedByServer.of(newer.map((name) => `${name} in a batch`))
          : asPuppetError(names)(error)
      )
    );
  });

  const snapshot = Effect.fn("Ratcam.snapshot")(function* snapshot({
    name,
    ...options
  }: typeof SnapshotRequest.Type) {
    if (snapshotDir === undefined) {
      return yield* RatcamRejected.because(
        "snapshot.render",
        "requires",
        "No snapshot folder is set. Ratcam writes the picture on its own machine and needs a folder there.",
        "set `RATCAM_SNAPSHOT_DIR` to a folder on the camera host."
      );
    }

    return yield* ask("snapshot.render", decoders.snapshot, {
      ...options,
      path: `${snapshotDir}/${name}.png`,
    });
  });

  const oncePerServer = (read: Read<typeof SchemaReport>) => Effect.gen(function* () {
    const info = yield* Effect.promise(() => stat(endpoint.path, { bigint: true }).catch(() => undefined));
    if (!info) {
      schemaCache = undefined;
      return yield* read;
    }
    const listener = `${info.dev}:${info.ino}:${info.ctimeNs}`;
    if (schemaCache?.listener !== listener) {
      const cached = yield* Effect.cached(read.pipe(Effect.onExit(exit => Effect.sync(() => {
        if (exit._tag === "Failure" && schemaCache?.listener === listener) schemaCache = undefined;
      }))));
      schemaCache = { listener, read: cached };
    }
    return yield* schemaCache.read;
  });

  const schema = oncePerServer(orLegacy(
    Effect.map(
      ask("puppet.schema", decoders.schema),
      (reply): typeof SchemaReport.Type => ({
        server: "puppet",
        surface: reply.surface ?? null,
        controls: controls.map(describeControls(reply)),
        arm_poses: (reply.hand_poses ?? []).map(({ name, quickest_ms }) => ({ name, min_ease_ms: quickest_ms })),
        ...(reply.policy ? { policy: reply.policy } : {}),
      })
    ),
    Effect.sync((): typeof SchemaReport.Type => ({
      server: "legacy", surface: null, arm_poses: [],
      controls: controls.map(control => ({
        ...control, supported: namesOf(control).some(name => legacyNames.has(name)),
      })),
    }))
  ));

  const publicFeed = Effect.gen(function* () {
    if ((yield* schema).server !== "legacy") return yield* UnsupportedByServer.of(["public performance.play"]);
    const { stats } = yield* ask("live.status", decoders.status);
    if (!stats.running) return yield* UnsupportedByServer.of(["ratcam live"]);
    return stats;
  });

  const play = Effect.fn("Ratcam.timing")(function* play(input?: typeof TimingInput.Type) {
    const stats = yield* publicFeed;
    const words = input?.words ?? line;
    const plan = input ? planTiming(input.settings, words) : { hands: [], head: [], skipped: [], duration: 0, dropped: 0 };
    const cues = timingCues(plan, words, stats.mouth > speakingAbove);
    yield* call("performance.play", { cues });
    return plan;
  });

  return RatcamDriver.of({
    timing: play,
    timingRest: Effect.asVoid(play()),
    feedUrl: Effect.map(publicFeed, stats => stats.url),
    inspect: input => ask("rig.inspect", Schema.decodeUnknownEffect(RigInspectOutput), input),
    rigSet: input => ask("rig.set", Schema.decodeUnknownEffect(RigSetOutput), input),
    schema,
    refreshSchema: Effect.suspend(() => {
      schemaCache = undefined;
      return schema;
    }),
    state,
    status: Effect.suspend(status),
    set,
    release: Effect.fn("Ratcam.release")((input) =>
      orLegacy(askAck("puppet.release", input), legacyRelease(input))
    ),
    reset: Effect.fn("Ratcam.reset")((input) =>
      orLegacy(askAck("puppet.reset", input), goIdle())
    ),
    panicReset: orLegacy(
      askAck("puppet.panic_reset", {}),
      Effect.suspend(() =>
        goIdle([{ command: "live.set", params: { idle: true, acting: true } }])
      )
    ),
    choreograph,
    liveSet: Effect.fn("Ratcam.liveSet")((input) =>
      Effect.andThen(call("live.set", input), status())
    ),
    expression: Effect.fn("Ratcam.expression")((input) =>
      Effect.asVoid(call("expression.apply", input))
    ),
    gaze: Effect.fn("Ratcam.gaze")((input) =>
      Effect.asVoid(call("gaze.target", input))
    ),
    gesture: Effect.fn("Ratcam.gesture")((input) =>
      Effect.asVoid(call("gesture.play", input))
    ),
    gestureRelease: Effect.asVoid(
      Effect.suspend(() => call("gesture.release"))
    ),
    equip: Effect.fn("Ratcam.equip")((input) => wardrobe("fit.equip", input)),
    unequip: Effect.fn("Ratcam.unequip")((input) =>
      wardrobe("fit.unequip", input)
    ),
    outfit: Effect.fn("Ratcam.outfit")((input) =>
      wardrobe("outfit.load", input)
    ),
    snapshot,
    batch,
    wait: Effect.fn("Ratcam.wait")((ms) => Effect.sleep(ms)),
  });
};

export const layerSocket = (options: SocketDriverOptions) =>
  Layer.succeed(RatcamDriver, makeSocketDriver(options));
