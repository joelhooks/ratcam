import { toExecuteCapability } from "@rat-stack/capability/code-mode";
import { Sandbox, invokeFailure } from "@rat-stack/capability/sandbox";
import type { Invoke } from "@rat-stack/capability/sandbox";
import { layerSubprocess } from "@rat-stack/capability/sandbox-node";
import { toToolkit } from "@rat-stack/capability/toolkit";
import { Effect, Layer, Result, Schema } from "effect";

import { ratcamMounts } from "./capabilities.js";
import { searchCapability } from "./search.js";

export const puppetRuntime = `const puppet = Object.freeze({
  timing: (settings, words) => tools.puppet.timing(words === undefined ? { settings } : { settings, words }),
  pose: (pose) => tools.puppet.pose(pose),
  set: (call) => tools.puppet.set(call),
  release: (paths, options) => tools.puppet.release(
    Array.isArray(paths) ? { ...options, paths } : { ...paths, ...options }
  ),
  choreograph: (beats, options) => tools.puppet.choreograph(
    Array.isArray(beats) ? { ...options, beats } : beats
  ),
  reset: (options) => tools.puppet.reset(options),
  panicReset: () => tools.puppet.panic_reset({}),
  state: (options) => tools.puppet.state(options),
  schema: (group) => tools.puppet.schema(group === undefined ? {} : { group }),
  wait: (ms) => tools.puppet.wait({ ms: Math.max(1, Math.ceil(ms)) }),
  status: () => tools.ratcam.live_status({}),
  live: (settings) => tools.ratcam.live_set(settings),
  expression: (preset, options) => tools.ratcam.expression_apply({ ...options, preset }),
  gaze: (target) => tools.ratcam.gaze_target(target),
  gesture: (name) => tools.ratcam.gesture_play({ name }),
  endGesture: () => tools.ratcam.gesture_release({}),
  equip: (id, options) => tools.ratcam.fit_equip({ ...options, id }),
  unequip: (id, options) => tools.ratcam.fit_unequip({ ...options, id }),
  outfit: (name, options) => tools.ratcam.outfit_load({ ...options, name }),
  snapshot: (name, options) => tools.ratcam.snapshot_render({ ...options, name }),
  batch: (commands, options) => tools.ratcam.batch({ ...options, commands }),
});`;

export const withPuppet = (code: string) =>
  `${puppetRuntime}\nreturn await (async () => {\n${code}\n})();`;

const runtimeBytes = new TextEncoder().encode(withPuppet("")).byteLength;

const decodeInput = new Map(
  ratcamMounts.codeMode.entries.map(({ name, capability }) => {
    const schema = capability.contract.input;
    const input: Schema.Codec<unknown, unknown> = Object.keys(schema.fields).length
      ? schema : Schema.Record(Schema.String, Schema.Never);

    return [
      String(name),
      Schema.decodeUnknownResult(input, {
        onExcessProperty: "error",
        errors: "all",
      }),
    ] as const;
  })
);


const writes = new Set(ratcamMounts.codeMode.entries
  .filter(({ capability }) => !capability.contract.annotations.readOnly)
  .map(({ name }) => String(name)));

type Sent = Set<{ name: string }>;

const explaining =
  (invoke: Invoke, sent: Sent): Invoke =>
  (name, input) =>
    Effect.suspend(() => {
      const decoded = decodeInput.get(name)?.(input);
      if (decoded && Result.isFailure(decoded)) {
        return Effect.succeed(invokeFailure(
          "InvalidInput",
          `${name} refused that input, so nothing changed. ${decoded.failure.message} Fix: find the right name with the \`search\` tool.`
        ));
      }
      // Include in-flight writes if the sandbox cuts off before a reply.
      const call = { name };
      if (writes.has(name)) sent.add(call);
      return Effect.map(invoke(name, input), (outcome) => {
        if (!outcome.ok && !["RatcamTimeout", "SocketClosed", "BadReply"].includes(outcome.diagnostic?.tag ?? "")) {
          sent.delete(call);
        }
        if (!outcome.ok && outcome.diagnostic?.kind === "PermissionDenied") {
          if (name === "puppet.panic_reset") {
            return invokeFailure("PermissionDenied", "Emergency reset requires RATCAM_GRANT=perform.");
          }
          return invokeFailure("PermissionDenied",
            "Permission denied. Ask the host for RATCAM_GRANT=produce. For on-air wardrobe changes also pass allowProgramChange: true.");
        }
        return outcome;
      });
    });

export const layerPuppetSandbox = Layer.effect(
  Sandbox,
  Effect.map(Sandbox, (inner) =>
    Sandbox.of({
      run: Effect.fn("PuppetSandbox.run")(
        (code, invoke, names, limits, input) => {
          const sent: Sent = new Set();
          return inner.run(
            withPuppet(code),
            explaining(invoke, sent),
            names,
            limits?.maxCodeBytes === undefined
              ? limits
              : { ...limits, maxCodeBytes: limits.maxCodeBytes + runtimeBytes },
            input
          ).pipe(Effect.map(run => {
            const { diagnostic } = run;
            const toolCalls = [...new Set([...sent].map(call => call.name))];
            if (!diagnostic || !toolCalls.length) return run;
            return {
              ...run,
              diagnostic: {
                ...diagnostic,
                message: `${diagnostic.message} Calls sent to tools: ${toolCalls.join(", ")}. Changes may have landed. Check rig.inspect for clothes or puppet.state() for holds before retrying.`,
              },
            };
          }));
        }
      ),
    })
  )
);

export const puppetNotes = [
  "A `puppet` object is in scope. Every method returns a promise: pose, timing, choreograph, release, reset, panicReset, state, schema, wait, set, status, live, expression, gaze, gesture, endGesture, equip, unequip, outfit, snapshot, batch.",
  '`await puppet.pose({ easeMs: 350, ttlMs: 2000, eyes: { gaze: "lens", blink: 0.4 }, ears: { left: { flick: 0.8 } }, arms: { left: { pose: "waving" } } })`',
  '`const { settles_ms } = await puppet.choreograph([{ at: 0, pose: { body: { head: { roll: 8 } } } }, { at: 600, release: ["body.head"] }]); await puppet.wait(settles_ms);` plays on the camera\'s own clock.',
  '`await puppet.release(["arms.left", "eyes"], { easeMs: 400 })` lets go; no names means everything in your grant. `await puppet.panicReset()` is the way out.',
  "Left and right are the rat's own. Places are mm, turns are degrees. Check `puppet.schema()` for support and air restrictions. Clothes, props, camera, lights and background require `produce` even off air. On air also pass `allowProgramChange`. Mouth shapes are refused while he talks. Read `notes` and `unsupported` in each reply. Failures carry `_tag` and a fix. Call `search` for ranges and scripts.",
] as const;

export const ratcamExecute = toExecuteCapability(
  ratcamMounts.codeMode.entries,
  { notes: puppetNotes }
);

export const ratcamCodeMode = toToolkit([
  searchCapability,
  ratcamExecute.capability,
]);

export const codeModeLimits = {
  maxOutputBytes: 262_144,
  maxToolCalls: 200,
} as const;

export const layerCodeModeSandbox = layerPuppetSandbox.pipe(
  Layer.provide(layerSubprocess({ ...codeModeLimits, timeout: "150 seconds" }))
);
