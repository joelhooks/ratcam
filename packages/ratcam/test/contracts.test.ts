import { expect, it } from "@effect/vitest";
import { Effect, Result, Schema } from "effect";

import { ratcamCapabilities, ratcamMounts } from "../src/capabilities.js";
import {
  controlNames,
  controls,
  namesOf,
} from "../src/controls.js";
import { hands, shots } from "../src/limits.js";
import { BatchCommand } from "../src/live.js";
import { policy, poseSettleMs } from "../src/policy.js";
import {
  PoseInput,
  posePaths,
  toControlNames,
  toPuppetSet,
} from "../src/pose.js";
import {
  PuppetChoreography,
  PuppetPatch,
  PuppetSetRequest,
} from "../src/puppet.js";
import { makeFakeRat } from "../src/fake.js";
import { methodSafety } from "../src/safety.js";
import reference from "./fixtures/puppet-contract.json" with { type: "json" };
import { commands } from "../src/generated.js";

const strict = { onExcessProperty: "error" } as const;

const decodePose = Schema.decodeUnknownEffect(PoseInput, strict);

const decodeSet = Schema.decodeUnknownEffect(PuppetSetRequest, strict);

const decodeRoutine = Schema.decodeUnknownEffect(PuppetChoreography, strict);

const decodeBatchCommand = Schema.decodeUnknownEffect(BatchCommand, strict);

const accepted = <A, E>(attempt: Effect.Effect<A, E>) =>
  Effect.map(Effect.result(attempt), Result.isSuccess);

it.effect("a compound pose decodes and lands on ratcam's own names", () =>
  Effect.gen(function* checkPose() {
    const pose = yield* decodePose({
      easeMs: 350,
      eyes: { gaze: "lens", pupil: 0.85, blinkL: 1, blinkR: 0 },
      ears: { left: { perk: 0.9 } },
      arms: {
        left: { target: [22, -16, 28], hand: "point" },
        right: { plant: 1 },
      },
      mouth: { smirkL: 0.7 },
      camera: { zoom: 1.15 },
    });

    expect(yield* toPuppetSet(pose)).toEqual({
      ease_ms: 350,
      patch: {
        eyes: {
          gaze_target: "lens",
          pupil_l: 0.85,
          pupil_r: 0.85,
          blink_l: 1,
          blink_r: 0,
        },
        ears: { left: { perk: 0.9 } },
        arms: {
          left: { target_mm: [22, -16, 28], preset: "point" },
          right: { plant: 1 },
        },
        expressions: { smirk_l: 0.7 },
        camera: { zoom: 1.15 },
      },
    });
  })
);

it.effect("unknown fields and bad options are refused at every depth", () =>
  Effect.gen(function* checkRefusals() {
    const poses = [
      { eyes: { blinkLeft: 1 } },
      { tail: { wag: 1 } },
      { arms: { left: { hand: "claw" } } },
      { arms: { left: { pose: "saluting" } } },
      { arms: { left: { target: [1, 2] } } },
      { priority: 101 },
      { ttlMs: -1 },
      { mode: "multiply" },
      { eyes: { blinkL: "shut" } },
      { stage: { equip: { headTop: "../crown" } } },
      { stage: { graphic: { id: "https://x" } } },
    ];

    const sets = [
      { eyes: { blink_l: 1 } },
      { patch: { eyes: { blinkL: 1 } } },
      { patch: {}, allowProgramChange: true },
    ];

    const routines = [
      { steps: [] },
      { steps: [{ at_ms: -1 }] },
      { steps: [{ at_ms: 0, override_lipsync: true }] },
    ];

    const commands = [
      { command: "data.init", params: {} },
      { command: "rig.set", params: { lids: 1 } },
      { command: "puppet.set", params: { patch: { eyes: { typo: 1 } } } },
    ];

    const outcomes = yield* Effect.all([
      ...poses.map((input) => accepted(decodePose(input))),
      ...sets.map((input) => accepted(decodeSet(input))),
      ...routines.map((input) => accepted(decodeRoutine(input))),
      ...commands.map((input) => accepted(decodeBatchCommand(input))),
    ]);

    expect(outcomes).toEqual(Array.from({ length: 20 }, () => false));
  })
);

it.effect("friendly names reach every control and nothing else", () =>
  Effect.gen(function* checkNames() {
    const reached = yield* Effect.forEach(posePaths, (path) =>
      toControlNames([path])
    );

    expect(new Set(reached.flat())).toEqual(new Set(controlNames));
  })
);

it("control defaults, ranges and units match the protocol fixture", () => {
  const ours = controls
    .filter(({ kind }) => kind === "number")
    .map(({ path, unit, rest, hard, safe }) => ({
      path,
      unit,
      rest: [rest].flat(),
      hard,
      safe,
    }));

  const byPath = (a: { path: string }, b: { path: string }) =>
    a.path.localeCompare(b.path);

  const theirs = reference.controls;
  expect(ours.toSorted(byPath)).toEqual(theirs.toSorted(byPath));
});

it("simulator choices, policy, hands and shots match the fixture", () => {
  const numbers = new Set(reference.controls.map(({ path }) => path));

  const picks = controls
    .filter(({ kind }) => kind === "choice")
    .flatMap(namesOf)
    .filter((name) => !numbers.has(name));

  expect(new Set(picks)).toEqual(
    new Set(reference.choices.map(({ path }) => path))
  );

  expect(reference.policy).toMatchObject(policy);

  expect(
    reference.hand_poses.map(({ name, quickest_ms }) => [name, quickest_ms])
  ).toEqual(Object.entries(poseSettleMs));
  expect(hands).toEqual(reference.hands);

  expect(
    Object.fromEntries(
      Object.entries(shots).map(([name, { pos, target, fov }]) => [
        name,
        { pos_mm: pos, target_mm: target, fov_deg: fov },
      ])
    )
  ).toEqual(reference.shots);
});


it.effect.prop(
  "any patch the schema makes survives a trip through JSON",
  { patch: PuppetPatch },
  ({ patch }) =>
    Effect.gen(function* checkRoundTrip() {
      const sent: unknown = JSON.parse(JSON.stringify({ patch }));

      expect(yield* decodeSet(sent)).toEqual(sent);
    })
);

it.effect("the invented simulator exercises all readiness states", () =>
  Effect.gen(function* () {
    const report = yield* makeFakeRat().driver.schema;
    expect(new Set(report.controls.map(c => c.status))).toEqual(new Set([
      "works_today", "needs_wiring", "needs_new_art",
    ]));
  })
);

it("annotations follow each command's effect", () => {
  const wrong = ratcamCapabilities
    .map(({ contract }) => contract)
    .filter(
      ({ authorization: { action }, annotations }) =>
        annotations.readOnly !== (action === "ratcam.read") ||
        annotations.destructive !== (action === "ratcam.edit")
    );

  expect(wrong.map(({ name }) => name)).toEqual([]);

  const unsafe = methodSafety.filter(
    ({ effect, onAir }) => effect === "read" && onAir !== "safe"
  );

  expect(unsafe).toEqual([]);
});

it("every ratcam command is classed, and blocked ones have no tool", () => {
  const readOnly = [
    "commands.list",
    "commands.describe",
    "state.dump",
    "rig.get",
    "rig.inspect",
    "expression.list",
    "data.paths",

    "activity.list",
  ];

  const classed = new Map(
    methodSafety.map(({ method, onAir }) => [method, onAir])
  );

  expect(
    Object.keys(commands).filter(
      (name) => !classed.has(name) && !readOnly.includes(name)
    )
  ).toEqual([]);

  const flat = (name: string) => name.replaceAll(/[._]/gu, " ");

  const tools = new Set(
    [...ratcamMounts.codeMode.names.values()].map((name) =>
      flat(name.replace(/^ratcam_/u, ""))
    )
  );

  expect(
    [...classed]
      .filter(
        ([method, onAir]) => onAir === "blocked" && tools.has(flat(method))
      )
      .map(([method]) => method)
  ).toEqual([]);
});
