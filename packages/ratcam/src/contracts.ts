import type { AuthorizationSpec } from "@rat-stack/capability/authorize";
import { defineContract } from "@rat-stack/capability/contract";
import { Schema } from "effect";

import { TimingInput, TimingPlan } from "./timing.js";
import { SchemaReport } from "./driver.js";
import { RigInspectInput, RigInspectOutput, RigSetInput, RigSetOutput } from "./generated.js";
import { RatcamFailure } from "./errors.js";
import {
  Batch,
  BatchReceipt,
  ExpressionApply,
  FitEquip,
  FitUnequip,
  GazeTarget,
  GesturePlay,
  LiveSet,
  OutfitLoad,
  Snapshot,
  SnapshotRequest,
  Wardrobe,
} from "./live.js";
import { ChoreographInput, PoseInput, ReleaseInput } from "./pose.js";
import {
  AllowProgramChange,
  LiveStatus,
  OverrideLipsync,
  PuppetReset,
  PuppetSetRequest,
  PuppetState,
  PuppetStateQuery,
  Receipt,
} from "./puppet.js";

export const ratcamReadAuthorization = {
  action: "ratcam.read",
  policyClass: "invoke",
  surfaces: ["mcp", "code-mode"],
} as const satisfies AuthorizationSpec;

export const ratcamLiveAuthorization = {
  ...ratcamReadAuthorization,
  action: "ratcam.live",
} as const satisfies AuthorizationSpec;

export const ratcamEditAuthorization = {
  ...ratcamReadAuthorization,
  action: "ratcam.edit",
} as const satisfies AuthorizationSpec;

const read = {
  annotations: { readOnly: true, idempotent: true },
  authorization: ratcamReadAuthorization,
  failure: RatcamFailure,
};

const live = {
  authorization: ratcamLiveAuthorization,
  failure: RatcamFailure,
};

const liveAgain = { ...live, annotations: { idempotent: true } };

const edit = {
  annotations: { destructive: true },
  authorization: ratcamEditAuthorization,
  failure: RatcamFailure,
};

const programFlag = {
  allowProgramChange: Schema.optionalKey(AllowProgramChange),
};

export const Done = Schema.Struct({ done: Schema.Literal(true) });

const NoInput = Schema.Struct({});

export const inspectContract = defineContract("ratcam_rig_inspect", {
  ...read, input: RigInspectInput, output: RigInspectOutput,
  description: "Inspect the rig, landmarks and worn items in world coordinates.",
});
export const setRigContract = defineContract("ratcam_rig_set", {
  ...edit, input: RigSetInput, output: RigSetOutput,
  description: "Set raw rig values off air only. For live changes use puppet.pose.",
});

export const ratcamPuppetPoseContract = defineContract("ratcam_puppet_pose", {
  ...live,
  input: PoseInput,
  output: Receipt,
  description:
    "Pose any part of the camera rat: body, eyes, ears, mouth, whiskers, arms and fingers, camera, lighting, stage. Out-of-range values clamp and come back in clamped.",
});

export const ratcamPuppetSetContract = defineContract("ratcam_puppet_set", {
  ...live,
  input: PuppetSetRequest,
  output: Receipt,
  description:
    "Send an exact puppet.set call, with ratcam's own names under patch. Prefer pose.",
});

export const ratcamPuppetReleaseContract = defineContract(
  "ratcam_puppet_release",
  {
    ...liveAgain,
    input: ReleaseInput,
    output: Receipt,
    description:
      "Ease controls back to live idle and lip-sync. Name controls or groups, or omit paths to release everything in your grant. Under perform, a producer's scene routine keeps running.",
  }
);

export const ratcamPuppetTimingContract = defineContract("ratcam_puppet_timing", {
  ...live,
  input: TimingInput,
  output: TimingPlan,
  description: "Play rat-timing-1 settings on the public live rat. Optional weighted words in seconds. Replaces the current performance and returns the plan.",
});

export const ratcamPuppetChoreographContract = defineContract(
  "ratcam_puppet_choreograph",
  {
    ...live,
    input: ChoreographInput,
    output: Receipt,
    description:
      "Queue timed beats that ratcam plays on its own frame clock. Returns at once; settles_ms says how long it runs. Everything it took goes back to live at the end unless hold.",
  }
);

export const ratcamPuppetResetContract = defineContract("ratcam_puppet_reset", {
  ...liveAgain,
  input: PuppetReset,
  output: Receipt,
  description:
    "Drop every manual hold in your grant and stop the routine unless it holds a producer's scene under perform, eased as release eases them. ease_ms defaults to 180. 0 is at once off air; on air nothing snaps.",
});

export const ratcamPuppetPanicResetContract = defineContract(
  "ratcam_puppet_panic_reset",
  {
    ...liveAgain,
    input: NoInput,
    output: Receipt,
    description:
      "The way out, never refused. Every hold goes back to live idle and his voice within 120 ms, the routine stops, and new holds wait 1.5 s.",
  }
);

export const ratcamPuppetStateContract = defineContract("ratcam_puppet_state", {
  ...read,
  input: PuppetStateQuery,
  output: PuppetState,
  description:
    "Read what the puppet holds now: revision, on_air, voice, held controls and when they end, and the running routine. pose adds the worked-out pose; ahead_ms looks ahead.",
});

export const ratcamPuppetSchemaContract = defineContract(
  "ratcam_puppet_schema",
  {
    ...read,
    input: Schema.Struct({
      group: Schema.optionalKey(
        Schema.String.annotate({
          description: 'Only controls under this name, such as "arms.left".',
        })
      ),
    }),
    output: SchemaReport,
    description:
      "List controls and support for this ratcam. Include readiness, on-air clearance and named poses when the server reports them.",
  }
);

export const longestWaitMs = 30_000;

export const ratcamPuppetWaitContract = defineContract("ratcam_puppet_wait", {
  ...read,
  input: Schema.Struct({
    ms: Schema.Int.check(
      Schema.isBetween({ minimum: 1, maximum: longestWaitMs })
    ),
  }),
  output: Done,
  description:
    "Wait this many ms before the next call. Programs have no timers of their own.",
});

export const ratcamLiveStatusContract = defineContract("ratcam_live_status", {
  ...read,
  input: NoInput,
  output: LiveStatus,
  description:
    "Read the live camera: running, viewers, frame rate, size and voice.",
});

export const ratcamLiveSetContract = defineContract("ratcam_live_set", {
  ...live,
  input: Schema.Struct({
    ...LiveSet.fields,
    ...programFlag,
    overrideLipsync: Schema.optionalKey(OverrideLipsync),
  }),
  output: LiveStatus,
  description:
    "Tune idle life and acting. Picture settings need allowProgramChange on air, and lip-sync settings need overrideLipsync while he talks.",
});

export const ratcamExpressionApplyContract = defineContract(
  "ratcam_expression_apply",
  {
    ...live,
    input: Schema.Struct({ ...ExpressionApply.fields, ...programFlag }),
    output: Done,
    description:
      "Snap his whole face to a preset. eye-contact is his live rest and always safe; the others are guarded on air.",
  }
);

export const ratcamGazeTargetContract = defineContract("ratcam_gaze_target", {
  ...live,
  input: GazeTarget,
  output: Done,
  description:
    "Aim the eyes with ratcam's older gaze command. Prefer pose with eyes.gaze.",
});

export const ratcamGesturePlayContract = defineContract("ratcam_gesture_play", {
  ...live,
  input: GesturePlay,
  output: Done,
  description: "Play an authored paw gesture: beat or wave.",
});

export const ratcamGestureReleaseContract = defineContract(
  "ratcam_gesture_release",
  {
    ...liveAgain,
    input: NoInput,
    output: Done,
    description: "Ease an authored gesture back to rest.",
  }
);

export const ratcamFitEquipContract = defineContract("ratcam_fit_equip", {
  ...edit,
  input: Schema.Struct({ ...FitEquip.fields, ...programFlag }),
  output: Wardrobe,
  description:
    "Put a wardrobe item on. Items in the same slot come off. Guarded on air.",
});

export const ratcamFitUnequipContract = defineContract("ratcam_fit_unequip", {
  ...edit,
  input: Schema.Struct({ ...FitUnequip.fields, ...programFlag }),
  output: Wardrobe,
  description: "Take a wardrobe item off. Guarded on air.",
});

export const ratcamOutfitLoadContract = defineContract("ratcam_outfit_load", {
  ...edit,
  input: Schema.Struct({ ...OutfitLoad.fields, ...programFlag }),
  output: Wardrobe,
  description:
    "Wear a named outfit. Replaces everything except locked items. Guarded on air.",
});

export const ratcamSnapshotRenderContract = defineContract(
  "ratcam_snapshot_render",
  {
    ...edit,
    input: SnapshotRequest,
    output: Snapshot,
    description:
      "Render a still of the current pose to a PNG on the camera host, so you can look at your work.",
  }
);

export const ratcamBatchContract = defineContract("ratcam_batch", {
  ...edit,
  input: Schema.Struct({ ...Batch.fields, ...programFlag }),
  output: BatchReceipt,
  description:
    "Run several commands as one change. On failure clothes and rig go back; live settings and gestures don't. Guarded on air when a command inside it is.",
});
