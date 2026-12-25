import { NodeServices } from "@effect/platform-node";
import { expect, it } from "@effect/vitest";
import { Effect, Layer, type Schema } from "effect";
import { layerCodeModeSandbox, ratcamExecute } from "../src/codemode.js";
import { layerSocket } from "../src/driver.js";
import { commands } from "../src/generated.js";
import {
  ExpressionApply, FitEquip, FitUnequip, GazeTarget, GesturePlay, LiveSet,
  OutfitLoad, SnapshotRequest, performerSettings, programSettings,
} from "../src/live.js";
import { Endpoint } from "../src/rpc.js";
import { layerGrant, permits } from "../src/safety.js";
import { eye, planTiming } from "../src/timing.js";
import { makeFakeRat } from "../src/fake.js";
import { directCall } from "./support/direct.js";
import { puppetHandler, makeLegacyRat } from "./support/handlers.js";
import { startTdServer } from "./support/td-server.js";

it("reviews agent field names when the catalogue changes", () => {
  for (const [method, input] of [
    ["fit.equip", FitEquip], ["fit.unequip", FitUnequip], ["outfit.load", OutfitLoad],
    ["expression.apply", ExpressionApply], ["gesture.play", GesturePlay], ["gaze.target", GazeTarget],
  ] as const) {
    expect(Object.keys(input.fields).sort()).toEqual(Object.keys(commands[method].contract.input.fields).sort());
  }
  // No automatic shot control; stills use a host directory and the current time.
  expect([...Object.keys(LiveSet.fields), "setup_shot"].sort()).toEqual(
    Object.keys(commands["live.set"].contract.input.fields).sort());
  expect([...Object.keys(SnapshotRequest.fields).filter(k => k !== "name"), "path", "t"].sort()).toEqual(
    Object.keys(commands["snapshot.render"].contract.input.fields).sort());
});

it("only reviewed acting and speech fields belong to perform", () => {
  const canSet = (key: string) => permits("perform", {
    action: "ratcam.live", capabilityName: "ratcam_live_set", input: { [key]: false },
  });
  expect([...performerSettings, ...programSettings].sort()).toEqual(Object.keys(LiveSet.fields).sort());
  expect([...performerSettings].every(canSet)).toBe(true);
  expect(["idle", "look_aways", "mouth_gain"].every(canSet)).toBe(true);
  expect([...programSettings, "setup_shot", "future_field"].some(canSet)).toBe(false);
});

const producerCalls = [
  'puppet.equip("hat.wizard")',
  'puppet.unequip("hat.wizard")',
  'puppet.outfit("Studio")',
  'puppet.pose({stage:{equip:{headTop:"hat.wizard"}}})',
  'puppet.pose({stage:{unequip:["headTop"]}})',
  'puppet.set({patch:{stage:{equip:{head_top:"hat.wizard"}}}})',
  'puppet.choreograph([{at:0,pose:{eyes:{blink:1}}},{at:500,pose:{stage:{equip:{headTop:"hat.wizard"}}}}])',
  'puppet.pose({lighting:{background:"chroma"}})',
  'puppet.pose({camera:{zoom:1.1}})',
  'puppet.set({patch:{lighting:{key_intensity:1}}})',
  'puppet.choreograph([{at:0,pose:{camera:{zoom:1.1}}}])',
  'puppet.live({idle:true,chroma:true})',
  'puppet.live({bg:[0,1,0]})',
  'puppet.batch([{command:"fit.equip",params:{id:"hat.wizard"}}])',
  'puppet.batch([{command:"live.set",params:{room_light:true}}])',
  'tools.rig.set({gaze_yaw:3})',
  'puppet.snapshot("still")',
];

it.live("only performers and producers can play timing on the public feed", () =>
  Effect.gen(function* () {
    const rat = makeLegacyRat({ running: true });
    const { path } = yield* startTdServer({ handler: rat.handler });
    const socket = layerSocket({ endpoint: Endpoint.cases.Unix.make({ path }), timeoutMs: 5000 });
    const run = (grant: "observe" | "perform") => ratcamExecute.capability.handler({
      code: `return await puppet.timing(${JSON.stringify(eye)})`,
    }).pipe(Effect.provide(Layer.mergeAll(socket, layerGrant(grant), layerCodeModeSandbox)));
    yield* Effect.flip(run("observe"));
    expect(rat.calls).not.toContain("performance.play");
    expect((yield* run("perform")).result).toEqual(planTiming(eye));
    expect(rat.calls).toContain("performance.play");
  }).pipe(Effect.scoped, Effect.provide(NodeServices.layer))
);

for (const running of [false, true]) {
  it.live(`perform cannot change the scene before fallback (running=${running})`, () =>
    Effect.gen(function* () {
      const rat = makeLegacyRat({ running });
      const { path, requests } = yield* startTdServer({ handler: rat.handler });
      const services = Layer.mergeAll(
        layerSocket({ endpoint: Endpoint.cases.Unix.make({ path }), timeoutMs: 5000 }),
        layerGrant("perform"), layerCodeModeSandbox,
      );
      const run = (code: string) => ratcamExecute.capability.handler({ code: `return await ${code}` });
      yield* Effect.gen(function* () {
        for (const call of producerCalls) {
          const error = yield* Effect.flip(run(call));
          expect(error.message, call).toContain("RATCAM_GRANT=produce");
        }
        expect(yield* requests).toEqual([]);
        yield* run("puppet.live({idle:true,look_aways:false,mouth_gain:1})");
        expect(rat.calls).toContain("live.set");
      }).pipe(Effect.provide(services));
    }).pipe(Effect.scoped, Effect.provide(NodeServices.layer))
  );
}

for (const onAir of [false, true]) {
  it.live(`a producer's scene routine survives performer releases and replacement attempts (onAir=${onAir})`, () =>
    Effect.gen(function* () {
      const rat = makeFakeRat({ onAir });
      const { path } = yield* startTdServer({ handler: puppetHandler(rat) });
      const socket = layerSocket({ endpoint: Endpoint.cases.Unix.make({ path }), timeoutMs: 5000 });
      const run = (code: string, grant: "perform" | "produce" = "perform") =>
        ratcamExecute.capability.handler({ code: "return await puppet." + code }).pipe(
          Effect.provide(Layer.mergeAll(socket, layerGrant(grant), layerCodeModeSandbox))
        );
      yield* run('choreograph([{at:0,pose:{body:{head:{yaw:10}},camera:{zoom:1.1},lighting:{background:"chroma"},stage:{equip:{headTop:"hat.wizard"}}}},{at:6000,pose:{body:{head:{yaw:-10}}}}],{allowProgramChange:true})', "produce");
      yield* rat.advance(300);
      for (const call of ["release()", 'release(["all"])', "reset()"]) {
        expect(JSON.stringify((yield* run(call)).result)).toContain("may move him again");
        yield* rat.advance(600);
        const state = yield* rat.driver.state({});
        expect(state.script).not.toBeNull();
        expect(state.held.filter(h => h.by_script).map(h => h.control).sort()).toEqual([
          "camera.zoom", "lighting.bg_mode", "stage.head_top",
        ]);
      }
      for (const call of ['choreograph([{at:0,release:["all"]}])', 'choreograph([{at:0,pose:{eyes:{blink:1}}}])']) {
        const error = yield* Effect.flip(run(call));
        expect(error.message).toContain("producer's routine is running");
        expect(error.message).toContain("RATCAM_GRANT=produce");
        expect(error.message).not.toContain("may have landed");
      }
      expect((yield* Effect.flip(run("release([])"))).message).toContain("No controls selected");
      yield* run("panicReset()");
      yield* rat.advance(300);
      expect(yield* rat.driver.state({})).toMatchObject({ script: null, held: [] });
    }).pipe(Effect.scoped, Effect.provide(NodeServices.layer))
  );
}

it.live("a stale release rereads before replacing a routine, and never replaces the new scene", () =>
  Effect.gen(function* () {
    const rat = makeFakeRat();
    const handle = puppetHandler(rat);
    let reads = 0;
    const { path } = yield* startTdServer({
      handler: (method, params) => handle(method, params).pipe(Effect.tap(() => {
        if (method !== "puppet.state" || ++reads !== 1) return Effect.void;
        return rat.driver.choreograph({ steps: [
          { at_ms: 0, patch: { camera: { zoom: 1.1 } } },
          { at_ms: 6000, patch: { body: { head_yaw_deg: 10 } } },
        ] }).pipe(Effect.orDie);
      })),
    });
    const socket = layerSocket({ endpoint: Endpoint.cases.Unix.make({ path }), timeoutMs: 5000 });
    const result = yield* ratcamExecute.capability.handler({ code: "return await puppet.release()" }).pipe(
      Effect.provide(Layer.mergeAll(socket, layerGrant("perform"), layerCodeModeSandbox))
    );
    expect(reads).toBe(2);
    expect(JSON.stringify(result.result)).toContain("may move him again");
    expect((yield* rat.driver.state({})).script).not.toBeNull();
  }).pipe(Effect.scoped, Effect.provide(NodeServices.layer))
);

const releases: readonly [string, Schema.Json, string][] = [
  ["release", { paths: ["camera"] }, 'release(["camera"])'],
  ["release", {}, "release()"],
  ["release", { paths: ["all"] }, 'release(["all"])'],
  ["choreograph", { beats: [{ at: 0, release: ["all"] }] }, 'choreograph([{at:0,release:["all"]}])'],
  ["choreograph", { beats: [{ at: 0, release: ["all"], pose: { eyes: { blink: 1 } } }] },
    'choreograph([{at:0,release:["all"],pose:{eyes:{blink:1}}}])'],
  ["reset", {}, "reset()"],
  ["panic_reset", {}, "panicReset()"],
];

for (const onAir of [false, true]) {
  for (const direct of [false, true]) {
    it.live(`release scope on shared puppet (onAir=${onAir}, direct=${direct})`, () =>
      Effect.gen(function* () {
        const rat = makeFakeRat({ onAir });
        const { path } = yield* startTdServer({ handler: puppetHandler(rat) });
        const socket = layerSocket({ endpoint: Endpoint.cases.Unix.make({ path }), timeoutMs: 5000 });
        const run = (grant: "produce" | "perform" | "observe", code: string) =>
          ratcamExecute.capability.handler({ code: "return await puppet." + code }).pipe(
            Effect.provide(Layer.mergeAll(socket, layerGrant(grant), layerCodeModeSandbox)),
            Effect.match({ onSuccess: () => "ok", onFailure: error => error.message })
          );
        const call = (grant: "produce" | "perform" | "observe", method: string, args: Schema.Json, code: string) =>
          direct ? Effect.promise(() => directCall({ RATCAM_SOCKET: path, RATCAM_GRANT: grant }, "puppet__" + method, args))
            : run(grant, code);
        const held = Effect.map(rat.driver.state({}), state => state.held.map(h => h.control).sort());
        const scene = ["camera.zoom", "lighting.bg_mode", "stage.head_top"];
        for (const [method, args, code] of releases) {
          expect(yield* run("produce", 'pose({allowProgramChange:true,camera:{zoom:1.1},lighting:{background:"chroma"},stage:{equip:{headTop:"hat.wizard"}},eyes:{blink:1}})')).toBe("ok");
          yield* rat.advance(300);
          expect(yield* held).toEqual(expect.arrayContaining(scene));
          if (code !== 'release(["all"])') {
            yield* rat.driver.choreograph({ steps: [{ at_ms: 1500, patch: { body: { head_yaw_deg: 15 } } }] });
          }
          if (method === "panic_reset") {
            expect(yield* call("observe", method, args, code)).toContain("RATCAM_GRANT=perform");
            expect(yield* held).toEqual(expect.arrayContaining(scene));
          }
          const result = yield* call("perform", method, args, code);
          if (code.includes("camera")) {
            expect(result).toContain("RATCAM_GRANT=produce");
            expect(yield* held).toEqual(expect.arrayContaining(scene));
            continue;
          }
          expect(result, code).not.toContain('"isError":true');
          if (!direct) expect(result).toBe("ok");
          yield* rat.advance(1000);
          expect((yield* rat.driver.state({})).script, code).toBeNull();
          expect(yield* held, code).toEqual(method === "panic_reset" ? [] : scene);
        }
        yield* rat.advance(2000);
        expect(yield* run("produce", 'pose({allowProgramChange:true,camera:{zoom:1.1}})')).toBe("ok");
        yield* rat.advance(300);
        expect(yield* held).toContain("camera.zoom");
        yield* call("produce", "panic_reset", {}, "panicReset()");
        yield* rat.advance(1000);
        expect(yield* held).toEqual([]);
      }).pipe(Effect.scoped, Effect.provide(NodeServices.layer)), 30_000
    );
  }
}
