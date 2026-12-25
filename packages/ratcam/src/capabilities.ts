import { cartridge, composeCartridges } from "@rat-stack/capability/compose";
import { implement } from "@rat-stack/capability/implement";
import { Effect, Schema } from "effect";
import { AuthorizationDenied } from "@rat-stack/capability/authorize";
import type { Capability } from "@rat-stack/capability/contract";

import {
  inspectContract,
  setRigContract,
  ratcamBatchContract,
  ratcamExpressionApplyContract,
  ratcamFitEquipContract,
  ratcamFitUnequipContract,
  ratcamGazeTargetContract,
  ratcamGesturePlayContract,
  ratcamGestureReleaseContract,
  ratcamLiveSetContract,
  ratcamLiveStatusContract,
  ratcamOutfitLoadContract,
  ratcamPuppetChoreographContract,
  ratcamPuppetPanicResetContract,
  ratcamPuppetPoseContract,
  ratcamPuppetReleaseContract,
  ratcamPuppetResetContract,
  ratcamPuppetSchemaContract,
  ratcamPuppetSetContract,
  ratcamPuppetStateContract,
  ratcamPuppetWaitContract,
  ratcamPuppetTimingContract,
  ratcamSnapshotRenderContract,
} from "./contracts.js";
import { patchNames, performerGroups, under } from "./controls.js";
import { RatcamRejected, OnAirGuarded, RevisionConflict, UnsupportedByServer } from "./errors.js";
import { RatcamDriver } from "./driver.js";
import { livePreset, programSettings, speechSettings } from "./live.js";
import type { BatchCommand } from "./live.js";
import { ownedBy, policy } from "./policy.js";
import { toChoreography, toControlNames, toPuppetSet } from "./pose.js";
import type {
  PuppetChoreography,
  PuppetSetRequest,
  PuppetState,
} from "./puppet.js";
import { CurrentGrant, guard } from "./safety.js";
import type { GuardRequest } from "./safety.js";

const done = { done: true } as const;


const setNames = ({ mode, patch }: typeof PuppetSetRequest.Type) =>
  mode === "release" ? [] : patchNames(patch);

const sendSet = Effect.fnUntraced(function* sendSet(
  set: typeof PuppetSetRequest.Type
) {
  const driver = yield* RatcamDriver;
  yield* guard({ names: setNames(set) });

  return yield* driver.set(set);
});

const routineGuard = ({
  steps,
  override_lipsync: takesVoice = false,
}: typeof PuppetChoreography.Type) => {
  const names = steps
    .filter(({ mode }) => mode !== "release")
    .flatMap(({ patch }) => patchNames(patch));

  return { names, speech: takesVoice ? [] : ownedBy(names, "speech") };
};

const guardedSettings = (
  settings: object,
  guarded: readonly string[]
): readonly string[] =>
  Object.keys(settings).filter((name) => guarded.includes(name));

const commandGuard = (item: typeof BatchCommand.Type): GuardRequest => {
  switch (item.command) {
    case "puppet.set": {
      return { names: setNames(item.params) };
    }

    case "puppet.choreograph": {
      return routineGuard(item.params);
    }

    case "live.set": {
      return {
        program: guardedSettings(item.params, programSettings),
        speech: guardedSettings(item.params, speechSettings),
      };
    }

    case "expression.apply": {
      return item.params.preset === livePreset
        ? {}
        : { program: [item.command] };
    }

    case "fit.equip":
    case "fit.unequip":
    case "outfit.load": {
      return { program: [item.command] };
    }

    default: {
      return {};
    }
  }
};

const sceneRoutine = (state: typeof PuppetState.Type) =>
  state.script !== null && state.held.some(hold =>
    hold.by_script && /^(stage|camera|lighting)\./u.test(hold.control));

// Only an explicit revision conflict proves the server didn't start the
// routine. Read again before retrying; never retry an ambiguous failure.
const retryConflict = { times: 2, while: (error: { _tag: string }) => error._tag === "RevisionConflict" };

const tryRelease = Effect.fnUntraced(function* tryRelease(ease_ms = policy.ease_ms) {
  const driver = yield* RatcamDriver;
  const state = yield* driver.state({});
  const release = driver.release({ controls: performerGroups, ease_ms });
  if (state.server === "legacy") return yield* release;
  if (sceneRoutine(state)) {
    const receipt = yield* release;
    return { ...receipt, notes: [...receipt.notes, "A producer's routine is still running and may move him again."] };
  }
  const alreadyFree = Effect.map(release, receipt => ({
    ...receipt, notes: [...receipt.notes, "Emergency reset already released the rat."],
  }));
  if (state.panic_ms > 0) return yield* alreadyFree;
  // A long ease is valid for a release but exceeds the on-air script limit.
  if (!state.script && state.on_air && ease_ms > policy.script_max_on_air_ms) return yield* release;
  // A group release alone leaves future beats queued. Replace the script
  // only if the same revision still owns the single routine slot.
  return yield* driver.choreograph({
    steps: [{ at_ms: 0, release: performerGroups, ease_ms }],
    ...(state.revision === null ? {} : { if_revision: state.revision }),
  }).pipe(
    Effect.map(receipt => ({
      ...receipt,
      // A release-only beat reports no moved controls. The revision check
      // ties this list of holds to the beat the server accepted.
      controls: state.held.map(h => h.control).filter(name => performerGroups.some(group => under(name, group))),
    })),
    Effect.catchTag("PanicHold", () => alreadyFree)
  );
});

const releasePerformer = (ease_ms: number = policy.ease_ms) => tryRelease(ease_ms).pipe(
  Effect.retry(retryConflict),
  Effect.catchTag("RevisionConflict", () => Effect.gen(function* () {
    const driver = yield* RatcamDriver;
    const receipt = yield* driver.release({ controls: performerGroups, ease_ms });
    return { ...receipt, notes: [...receipt.notes, "A running routine may move him again. To stop an unprotected routine, call puppet.choreograph([{at:0,release:['all']}])."] };
  }))
);

const queuePerformer = Effect.fnUntraced(function* queuePerformer(routine: typeof PuppetChoreography.Type, busy = false) {
  const driver = yield* RatcamDriver;
  const state = yield* driver.state({});
  if (sceneRoutine(state)) {
    return yield* RatcamRejected.because("puppet.choreograph", "scene_held", "A producer's routine is running and holds the scene. Wait for it to finish or ask the host for RATCAM_GRANT=produce.");
  }
  // A caller's precondition must match the state we just reviewed, not a
  // future revision which could belong to a different routine.
  if (state.revision !== null && routine.if_revision !== undefined && routine.if_revision !== state.revision) {
    return yield* RevisionConflict.between(routine.if_revision, state.revision);
  }
  const receipt = yield* driver.choreograph({
    ...routine,
    ...(busy || state.revision === null ? {} : { if_revision: state.revision }),
    steps: routine.steps.map(step => step.release?.includes("all")
      ? { ...step, release: performerGroups }
      : step),
  });
  return busy ? {
    ...receipt,
    notes: [...receipt.notes, "The rat kept moving. Sent without a revision check after rechecking the scene."],
  } : receipt;
});

const puppetCapabilities = [
  implement(
    ratcamPuppetTimingContract,
    Effect.fn("Ratcam.playTiming")(function* playTiming(input) {
      const driver = yield* RatcamDriver;
      if (!driver.timing) return yield* UnsupportedByServer.of(["public performance.play"]);
      return yield* driver.timing(input);
    })
  ),
  withGrantHint(implement(
    ratcamPuppetPoseContract,
    Effect.fn("Ratcam.pose")(function* pose(input) {
      return yield* sendSet(yield* toPuppetSet(input));
    })
  )),
  withGrantHint(implement(
    ratcamPuppetSetContract,
    Effect.fn("Ratcam.setPatch")(function* setPatch(input) {
      return yield* sendSet(input);
    })
  )),
  withGrantHint(implement(
    ratcamPuppetReleaseContract,
    Effect.fn("Ratcam.letGo")(function* letGo({ paths, easeMs }) {
      const driver = yield* RatcamDriver;

      const controls = paths === undefined ? ["all"] : yield* toControlNames(paths);
      if (controls.includes("all") && (yield* CurrentGrant) !== "produce") {
        return yield* releasePerformer(easeMs);
      }
      return yield* driver.release({
        controls,
        ...(easeMs === undefined ? {} : { ease_ms: easeMs }),
      });
    })
  )),
  withGrantHint(implement(
    ratcamPuppetChoreographContract,
    Effect.fn("Ratcam.queueRoutine")(function* queueRoutine(input) {
      const driver = yield* RatcamDriver;
      const routine = yield* toChoreography(input);
      yield* guard(routineGuard(routine));

      if ((yield* CurrentGrant) === "produce") return yield* driver.choreograph(routine);
      const queue = queuePerformer(routine);
      if (routine.if_revision !== undefined) return yield* queue;
      return yield* queue.pipe(
        Effect.retry(retryConflict),
        // Recheck scene ownership, but don't race every frame forever.
        Effect.catchTag("RevisionConflict", () => queuePerformer(routine, true))
      );
    })
  )),
  implement(
    ratcamPuppetResetContract,
    Effect.fn("Ratcam.easeHome")(function* easeHome({
      ease_ms: ease = policy.ease_ms,
    }) {
      const driver = yield* RatcamDriver;

      return (yield* CurrentGrant) === "produce"
        ? yield* driver.reset({ ease_ms: ease })
        : yield* releasePerformer(ease);
    })
  ),
  withGrantHint(implement(
    ratcamPuppetPanicResetContract,
    Effect.fn("Ratcam.panic")(function* panic() {
      const driver = yield* RatcamDriver;

      return yield* driver.panicReset;
    })
  )),
  implement(
    ratcamPuppetStateContract,
    Effect.fn("Ratcam.readState")(function* readState(query) {
      const driver = yield* RatcamDriver;

      return yield* driver.state(query);
    })
  ),
  implement(
    ratcamPuppetSchemaContract,
    Effect.fn("Ratcam.readSchema")(function* readSchema({ group = "all" }) {
      const driver = yield* RatcamDriver;
      const report = yield* (driver.refreshSchema ?? driver.schema);

      return {
        ...report,
        controls: report.controls.filter(({ path }) => under(path, group)),
      };
    })
  ),
  implement(
    ratcamPuppetWaitContract,
    Effect.fn("Ratcam.pause")(function* pause({ ms }) {
      const driver = yield* RatcamDriver;
      yield* driver.wait(ms);

      return done;
    })
  ),
] as const;

// The authorization projection normalizes denials. Add the local recovery
// instruction after that boundary, without changing the verdict.
function withGrantHint<C extends
  typeof ratcamFitEquipContract | typeof ratcamFitUnequipContract | typeof ratcamOutfitLoadContract |
  typeof ratcamBatchContract | typeof ratcamSnapshotRenderContract | typeof setRigContract |
  typeof ratcamLiveSetContract | typeof ratcamPuppetPoseContract | typeof ratcamPuppetSetContract |
  typeof ratcamPuppetChoreographContract | typeof ratcamPuppetReleaseContract | typeof ratcamPuppetPanicResetContract
>(
  capability: Capability<C, RatcamDriver>
) {
  return {
    ...capability,
    handler: (input: C["input"]["Type"]) => capability.handler(input).pipe(
      Effect.mapError(error => Schema.is(AuthorizationDenied)(error)
        ? new AuthorizationDenied({ ...error, reason: capability.contract === ratcamPuppetPanicResetContract ? "Ask the host for RATCAM_GRANT=perform" : "Ask the host for RATCAM_GRANT=produce" })
        : error)
    ),
  };
}

const cameraCapabilities = [
  implement(
    ratcamLiveStatusContract,
    Effect.fn("Ratcam.readStatus")(function* readStatus() {
      const driver = yield* RatcamDriver;

      return yield* driver.status;
    })
  ),
  withGrantHint(implement(
    ratcamLiveSetContract,
    Effect.fn("Ratcam.tune")(function* tune({
      allowProgramChange,
      overrideLipsync,
      ...settings
    }) {
      const driver = yield* RatcamDriver;

      yield* guard({
        allowProgramChange,
        program: guardedSettings(settings, programSettings),
        speech:
          overrideLipsync === true
            ? []
            : guardedSettings(settings, speechSettings),
      });

      return yield* driver.liveSet(settings);
    })
  )),
  implement(
    ratcamExpressionApplyContract,
    Effect.fn("Ratcam.express")(function* express({
      allowProgramChange,
      preset,
    }) {
      const driver = yield* RatcamDriver;

      yield* guard({
        allowProgramChange,
        program: preset === livePreset ? [] : ["expression.apply"],
      });

      yield* driver.expression({ preset });

      return done;
    })
  ),
  implement(
    ratcamGazeTargetContract,
    Effect.fn("Ratcam.look")(function* look(input) {
      const driver = yield* RatcamDriver;
      yield* driver.gaze(input);

      return done;
    })
  ),
  implement(
    ratcamGesturePlayContract,
    Effect.fn("Ratcam.playGesture")(function* playGesture(input) {
      const driver = yield* RatcamDriver;
      yield* driver.gesture(input);

      return done;
    })
  ),
  implement(
    ratcamGestureReleaseContract,
    Effect.fn("Ratcam.endGesture")(function* endGesture() {
      const driver = yield* RatcamDriver;
      yield* driver.gestureRelease;

      return done;
    })
  ),
  withGrantHint(implement(
    ratcamFitEquipContract,
    Effect.fn("Ratcam.putOn")(function* putOn({ allowProgramChange, ...item }) {
      const driver = yield* RatcamDriver;
      yield* guard({ allowProgramChange, program: ["fit.equip"] });

      return yield* driver.equip(item);
    })
  )),
  withGrantHint(implement(
    ratcamFitUnequipContract,
    Effect.fn("Ratcam.takeOff")(function* takeOff({
      allowProgramChange,
      ...item
    }) {
      const driver = yield* RatcamDriver;
      yield* guard({ allowProgramChange, program: ["fit.unequip"] });

      return yield* driver.unequip(item);
    })
  )),
  withGrantHint(implement(
    ratcamOutfitLoadContract,
    Effect.fn("Ratcam.wear")(function* wear({ allowProgramChange, ...outfit }) {
      const driver = yield* RatcamDriver;
      yield* guard({ allowProgramChange, program: ["outfit.load"] });

      return yield* driver.outfit(outfit);
    })
  )),
  withGrantHint(implement(
    ratcamSnapshotRenderContract,
    Effect.fn("Ratcam.still")(function* still(input) {
      const driver = yield* RatcamDriver;

      return yield* driver.snapshot(input);
    })
  )),
  withGrantHint(implement(
    ratcamBatchContract,
    Effect.fn("Ratcam.runBatch")(function* runBatch({
      allowProgramChange,
      commands,
    }) {
      const driver = yield* RatcamDriver;
      const guards = commands.map(commandGuard);

      yield* guard({
        allowProgramChange,
        names: guards.flatMap(({ names = [] }) => names),
        speech: guards.flatMap(({ speech = [] }) => speech),
        program: guards.flatMap(({ program = [] }) => program),
      });

      return yield* driver.batch({ commands });
    })
  )),
] as const;

const rigCapabilities = [
  implement(inspectContract, input => Effect.gen(function* () {
    const driver = yield* RatcamDriver;
    if (!driver.inspect) return yield* UnsupportedByServer.of(["rig.inspect"]);
    return yield* driver.inspect(input);
  })),
  withGrantHint(implement(setRigContract, input => Effect.gen(function* () {
    const driver = yield* RatcamDriver;
    if (!driver.rigSet) return yield* UnsupportedByServer.of(["rig.set"]);
    if ((yield* driver.status).on_air) return yield* new OnAirGuarded({
      actions: ["rig.set"], message: "Raw rig changes are disabled on air. Use puppet.pose instead.",
    });
    return yield* driver.rigSet(input);
  }))),
] as const;

export const ratcamCapabilities = [
  ...rigCapabilities,
  ...puppetCapabilities,
  ...cameraCapabilities,
] as const;

export const ratcamMounts = composeCartridges({
  rig: cartridge(rigCapabilities).pick(
    { inspect: "ratcam_rig_inspect", set: "ratcam_rig_set" },
    ["mcp", "code-mode"]
  ),
  puppet: cartridge(puppetCapabilities).pick(
    {
      pose: "ratcam_puppet_pose",
      set: "ratcam_puppet_set",
      release: "ratcam_puppet_release",
      choreograph: "ratcam_puppet_choreograph",
      timing: "ratcam_puppet_timing",
      reset: "ratcam_puppet_reset",
      panic_reset: "ratcam_puppet_panic_reset",
      state: "ratcam_puppet_state",
      schema: "ratcam_puppet_schema",
      wait: "ratcam_puppet_wait",
    },
    ["mcp", "code-mode"]
  ),
  ratcam: cartridge(cameraCapabilities).pick(
    {
      live_status: "ratcam_live_status",
      live_set: "ratcam_live_set",
      expression_apply: "ratcam_expression_apply",
      gaze_target: "ratcam_gaze_target",
      gesture_play: "ratcam_gesture_play",
      gesture_release: "ratcam_gesture_release",
      fit_equip: "ratcam_fit_equip",
      fit_unequip: "ratcam_fit_unequip",
      outfit_load: "ratcam_outfit_load",
      snapshot_render: "ratcam_snapshot_render",
      batch: "ratcam_batch",
    },
    ["mcp", "code-mode"]
  ),
});
