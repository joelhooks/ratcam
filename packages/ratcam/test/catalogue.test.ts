import { expect, it } from "@effect/vitest";
import { Effect, Schema } from "effect";
import { ratcamMounts } from "../src/capabilities.js";
import { autoLayer, decodeInput } from "../src/client.js";
import { commands, BoothCue, PerformanceCue, Beat } from "../src/generated.js";
import { Batch } from "../src/live.js";
import { Endpoint } from "../src/rpc.js";
import { startTdServer } from "./support/td-server.js";

it("keeps journal and producer cues separate from timed commands", () => {
  const camera = { tool: "camera_push_in" };
  const timed = { command: "rig.set", t: 1 };
  expect(Schema.is(BoothCue)(camera)).toBe(true);
  expect(Schema.is(BoothCue)(timed)).toBe(false);
  expect(Schema.is(PerformanceCue)(timed)).toBe(true);
  expect(Schema.is(PerformanceCue)(camera)).toBe(false);
  expect(Beat.fields.cue).toBe(BoothCue);
  expect(commands["booth.cue"].contract.input.fields.cue).toBe(BoothCue);
});

it("requires explicit review of catalogue changes and agent mounts", () => {
  expect(Object.keys(commands)).toHaveLength(46);
  const allowed = [
    "puppet.pose", "puppet.timing", "puppet.set", "puppet.release", "puppet.choreograph", "puppet.reset",
    "puppet.panic_reset", "puppet.state", "puppet.schema", "puppet.wait", "rig.set", "rig.inspect",
    "ratcam.live_status", "ratcam.live_set", "ratcam.expression_apply", "ratcam.gaze_target",
    "ratcam.gesture_play", "ratcam.gesture_release", "ratcam.fit_equip", "ratcam.fit_unequip",
    "ratcam.outfit_load", "ratcam.snapshot_render", "ratcam.batch",
  ];
  expect([...ratcamMounts.codeMode.names.keys()].sort()).toEqual(allowed.toSorted());
  expect([...ratcamMounts.mcp.names.keys()].sort()).toEqual(allowed.map(n => n.replace(".", "__")).sort());
  for (const name of ["character.list", "fits.list"] as const) expect(commands[name].contract.annotations.readOnly).toBe(true);
  for (const name of ["data.init", "snapshot.render", "window.capture", "outfit.save"] as const) expect(commands[name].contract.annotations.readOnly).toBe(false);
});

it.effect("rejects unknown keys including all fourteen empty inputs", () => Effect.gen(function* () {
  const empty = Object.values(commands).filter(c => !Object.keys(c.contract.input.fields).length);
  expect(empty).toHaveLength(14);
  for (const { contract } of [...empty, commands["rig.set"]]) {
    const failure = yield* Effect.flip(decodeInput(contract.name, contract.input, { gaze_yaww: 1 }));
    expect(failure.message).toContain("gaze_yaww");
  }
}));

it("a batch can only contain approved leaves, never another dispatcher", () => {
  const decode = Schema.decodeUnknownSync(Batch, { onExcessProperty: "error" });
  const leaf = { command: "fit.equip", params: { id: "hat.wizard" } };
  expect(decode({ commands: [leaf] }).commands).toHaveLength(1);
  for (const command of ["batch", "live.call", "live.voice", "booth.open", "booth.beat", "booth.cue", "booth.end", "performance.play", "commands.list", "commands.describe", "future.command"]) {
    expect(() => decode({ commands: [leaf, { command, params: {} }] })).toThrow();
  }
});

it.live("auto never falls back after sending a mutation", () => Effect.gen(function* () {
  const { path, requests } = yield* startTdServer({ handler: () => Effect.succeed({}), hangUp: true });
  const endpoint = Endpoint.cases.Unix.make({ path });
  const failure = yield* commands["fit.equip"].handler({ id: "hat.wizard" }).pipe(
    Effect.provide(autoLayer({ endpoint, timeoutMs: 2000 }, "missing-program")), Effect.flip,
  );
  expect(failure._tag).toBe("SocketClosed");
  expect(yield* requests).toHaveLength(1);
}));
