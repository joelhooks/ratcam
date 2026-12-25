import { NodeServices } from "@effect/platform-node";
import { expect, it } from "@effect/vitest";
import { Effect, Layer } from "effect";
import { layerCodeModeSandbox, ratcamExecute } from "../src/codemode.js";
import { layerSocket } from "../src/driver.js";
import { makeFakeRat } from "../src/fake.js";
import { Endpoint } from "../src/rpc.js";
import { layerGrant } from "../src/safety.js";
import { puppetHandler } from "./support/handlers.js";
import { startTdServer } from "./support/td-server.js";

it.live("a neighbour moving every frame cannot starve performer commands", () =>
  Effect.gen(function* () {
    const rat = makeFakeRat({ onAir: true });
    const handle = puppetHandler(rat);
    let frame = 0;
    let sceneAt = Infinity;
    const { path, requests } = yield* startTdServer({
      // Every reply takes one frame. A neighbour moves after the command
      // runs but before its result arrives, so each state is already stale.
      handler: (method, params) => handle(method, params).pipe(Effect.ensuring(
        Effect.gen(function* () {
          yield* Effect.sleep(33);
          frame++;
          yield* rat.driver.set({ patch: { body: { head_roll_deg: frame % 2 } }, ttl_ms: 500 });
          if (frame === sceneAt) {
            yield* rat.driver.choreograph({ allow_program_change: true, steps: [
              { at_ms: 0, patch: { camera: { zoom: 1.1 } } },
              { at_ms: 5000, patch: { eyes: { blink_l: 1 } } },
            ] });
          }
        }).pipe(Effect.orDie)
      )),
    });
    const socket = layerSocket({ endpoint: Endpoint.cases.Unix.make({ path }), timeoutMs: 5000 });
    const run = (code: string) => ratcamExecute.capability.handler({ code: `return await puppet.${code}` }).pipe(
      Effect.provide(Layer.mergeAll(socket, layerGrant("perform"), layerCodeModeSandbox))
    );
    const beat = '[{at:0,release:["eyes"]}]';
    const conflict = yield* Effect.flip(run(`choreograph(${beat},{revision:0})`));
    expect(conflict.message).toContain("revision");
    expect(yield* requests).toHaveLength(2);
    for (const call of ["release()", "reset()"]) {
      const result = JSON.stringify((yield* run(call)).result);
      expect(result).toContain("may move him again");
      expect(result).toContain("puppet.choreograph");
    }
    expect(JSON.stringify((yield* run(`choreograph(${beat})`)).result)).toContain("without a revision check");
    expect((yield* requests).at(-1)).not.toContain("if_revision");
    // The producer takes the scene just before the final state read.
    sceneAt = frame + 6;
    const denied = yield* Effect.flip(run(`choreograph(${beat})`));
    expect(denied.message).toContain("producer's routine");
    expect((yield* rat.driver.state({})).script).not.toBeNull();
  }).pipe(Effect.scoped, Effect.provide(NodeServices.layer))
);
