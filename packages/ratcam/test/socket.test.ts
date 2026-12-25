import { NodeServices } from "@effect/platform-node";
import { layerCodeModeSandbox, ratcamExecute } from "../src/codemode.js";
import { layerGrant } from "../src/safety.js";
import { symlink, unlink } from "node:fs/promises";
import { expect, it } from "@effect/vitest";
import { Effect } from "effect";

import { parseEndpoint, socketPathOf } from "../src/config.js";
import { guard } from "../src/safety.js";
import { searchPuppet } from "../src/search.js";
import { RatcamDriver, makeSocketDriver } from "../src/driver.js";
import { makeFakeRat } from "../src/fake.js";
import { Endpoint } from "../src/rpc.js";
import { makeLegacyRat, puppetHandler } from "./support/handlers.js";
import { CommandFailed, startTdServer } from "./support/td-server.js";
import type { TdServerOptions } from "./support/td-server.js";

const connect = Effect.fnUntraced(function* connect(
  options: TdServerOptions,
  timeoutMs = 5000
) {
  const { path, requests } = yield* startTdServer(options);

  return {
    requests,
    driver: makeSocketDriver({
      endpoint: Endpoint.cases.Unix.make({ path }),
      timeoutMs,
      snapshotDir: "/camera/stills",
    }),
  };
});

const tagOf = <A, E extends { readonly _tag: string }>(
  attempt: Effect.Effect<A, E>
) => Effect.map(Effect.flip(attempt), ({ _tag }) => _tag);

it.live("a rejection for another request is not this call's error", () =>
  Effect.gen(function* () {
    const { driver } = yield* connect({
      handler: puppetHandler(makeFakeRat()),
      reply: () => JSON.stringify({ jsonrpc: "2.0", id: -1, error: { code: -32001, message: "unrelated" } }) + "\n",
    });
    expect(yield* tagOf(driver.status)).toBe("BadReply");
  })
);

it.live("sends one JSON-RPC 2.0 line and reads the reply", () =>
  Effect.gen(function* checkFraming() {
    const { driver, requests } = yield* connect({
      handler: puppetHandler(makeFakeRat()),
    });

    const receipt = yield* driver.set({
      patch: { eyes: { blink_l: 1 } },
      ease_ms: 0,
    });

    expect(receipt).toMatchObject({
      server: "puppet",
      revision: 1,
      controls: ["eyes.blink_l"],
    });

    expect(yield* requests).toEqual([
      '{"jsonrpc":"2.0","id":1,"method":"puppet.set","params":{"patch":{"eyes":{"blink_l":1}},"ease_ms":0}}',
    ]);
  })
);

it.live("joins a reply that arrives in tiny pieces", () =>
  Effect.gen(function* checkPieces() {
    const { driver } = yield* connect({
      handler: puppetHandler(makeFakeRat()),
      pieceSize: 7,
    });

    const { controls, server } = yield* driver.schema;
    expect(server).toBe("puppet");
    expect(controls.length).toBeGreaterThan(110);
  })
);

it.live("shares one schema until a different server takes the socket path", () =>
  Effect.gen(function* () {
    const first = yield* startTdServer({ handler: puppetHandler(makeFakeRat()) });
    const next = yield* startTdServer({ handler: makeLegacyRat().handler });
    const path = first.path + ".link";
    yield* Effect.promise(() => symlink(first.path, path));
    const driver = makeSocketDriver({ endpoint: Endpoint.cases.Unix.make({ path }), timeoutMs: 5000 });
    yield* Effect.all([driver.schema, driver.schema], { concurrency: 2 });
    expect((yield* driver.schema).server).toBe("puppet");
    expect(yield* first.requests).toHaveLength(1);
    yield* Effect.promise(() => unlink(path).then(() => symlink(next.path, path)));
    expect((yield* driver.schema).server).toBe("legacy");
    expect((yield* driver.schema).server).toBe("legacy");
    expect(yield* next.requests).toHaveLength(1);
  })
);

it.live("explicit schema reads and clearance refusals refresh the cached policy", () =>
  Effect.gen(function* () {
    let denied: string[] = [];
    const { driver } = yield* connect({
      handler: method => method === "puppet.schema"
        ? Effect.succeed({ controls: [], policy: { not_cleared_for_air: denied } })
        : Effect.fail(new CommandFailed({ code: "not_cleared", message: "Policy changed" })),
    });
    yield* driver.schema;
    denied = ["eyes.blink"];
    expect((yield* driver.schema).policy?.not_cleared_for_air).toEqual([]);
    yield* ratcamExecute.capability.handler({ code: "return await puppet.schema()" }).pipe(
      Effect.provideService(RatcamDriver, driver),
      Effect.provide(layerGrant("perform")),
      Effect.provide(layerCodeModeSandbox),
      Effect.provide(NodeServices.layer),
    );
    expect((yield* driver.schema).policy?.not_cleared_for_air).toEqual(denied);
    denied = ["eyes.blink", "body.head_yaw_deg"];
    yield* Effect.flip(driver.set({ patch: { body: { head_yaw_deg: 10 } } }));
    expect((yield* driver.schema).policy?.not_cleared_for_air).toEqual(denied);
  })
);

it.live("search and clearance follow this server, including an absent list", () =>
  Effect.gen(function* () {
    const fallback = puppetHandler(makeFakeRat({ onAir: true }));
    for (const denied of [undefined, [], ["eyes.blink"]]) {
      const { driver } = yield* connect({
        handler: (method, input) => method === "puppet.schema"
          ? Effect.succeed({
              controls: [{ path: "eyes.blink", status: "needs_new_art" }],
              choices: [{ path: "eyes.gaze_target", status: "needs_wiring" }],
              policy: denied ? { not_cleared_for_air: denied } : {},
            })
          : fallback(method, input),
      });
      const report = yield* driver.schema;
      const [hit] = searchPuppet("eyes blink", 1, 0, report).matches;
      expect(hit?.status).toBe("needs_new_art");
      expect(hit?.on_air_cleared).toBe(denied && !denied.length);
      expect(report.controls.find(c => c.path === "eyes.gaze_target")?.status).toBe("needs_wiring");
      const check = (name: string) => guard({ names: [name] }).pipe(Effect.provideService(RatcamDriver, driver));
      yield* check("arms.left.target_mm");
      if (denied?.length) expect(yield* tagOf(check("eyes.blink"))).toBe("NotClearedForAir");
      else yield* check("eyes.blink");
    }
  })
);

it.live("keeps ratcam's own code and hint on an error", () =>
  Effect.gen(function* checkHints() {
    const { driver } = yield* connect({
      handler: () =>
        Effect.fail(
          new CommandFailed({
            code: "locked",
            message: "crown.circuit is locked",
            hint: "unlock it first: fit.lock {id, locked: false}",
          })
        ),
    });

    expect(
      yield* Effect.flip(driver.equip({ id: "hat.beanie" }))
    ).toMatchObject({
      _tag: "RatcamRejected",
      method: "fit.equip",
      code: "locked",
      hint: "unlock it first: fit.lock {id, locked: false}",
      message:
        "crown.circuit is locked. Fix: unlock it first: fit.lock {id, locked: false}",
    });
  })
);

it.live("names each way the wire can break", () =>
  Effect.gen(function* checkBreaks() {
    const handler = puppetHandler(makeFakeRat());

    const broken: readonly TdServerOptions[] = [
      { handler, hangUp: true },
      { handler, reply: () => "not json\n" },
      { handler, reply: (line) => line.replace('"id":1', '"id":99') },
      { handler, reply: () => '{"jsonrpc":"2.0","id":1}\n' },
      {
        handler,
        reply: () => '{"jsonrpc":"2.0","id":1,"result":{"revision":"x"}}\n',
      },
    ];

    const tags = yield* Effect.forEach(
      broken,
      Effect.fnUntraced(function* breakWire(options) {
        const { driver } = yield* connect(options);

        return yield* tagOf(driver.state({}));
      })
    );

    expect(tags).toEqual(broken.map((_, i) => i === 0 ? "SocketClosed" : "BadReply"));

    const { driver: silent } = yield* connect({ handler, mute: true }, 100);

    const timedOut = yield* Effect.flip(
      silent.set({ patch: { eyes: { blink_l: 1 } } })
    );

    expect(timedOut._tag).toBe("RatcamTimeout");
    expect(timedOut.message).toContain("may still have landed");

    const nobody = makeSocketDriver({
      endpoint: Endpoint.cases.Unix.make({ path: "/nowhere/td.sock" }),
      timeoutMs: 500,
    });

    expect(yield* tagOf(nobody.status)).toBe("RatcamUnreachable");
  })
);

it.live("an older ratcam gets rig.set, and lost features are listed", () =>
  Effect.gen(function* checkLegacySet() {
    const legacy = makeLegacyRat();
    const { driver } = yield* connect({ handler: legacy.handler });

    const receipt = yield* driver.set({
      ease_ms: 350,
      patch: {
        body: { head_yaw_deg: 12 },
        eyes: { gaze_target: "lens", blink_l: 1, blink_r: 0, pupil_l: 0.8 },
        ears: { left: { back: 0.6 }, right: { back: 0.6 } },
        arms: { left: { pose: "waving", index: 1 } },
      },
    });

    expect(receipt).toMatchObject({
      server: "legacy",
      revision: null,
      controls: [
        "ears.left.back",
        "ears.right.back",
        "body.head_yaw_deg",
        "eyes.gaze_target",
        "arms.left.pose",
      ],
      unsupported: [
        "eyes.blink_l",
        "eyes.blink_r",
        "eyes.pupil_l",
        "arms.left.index",
      ],
    });

    expect(receipt.notes.join("; ")).toContain("can't ease");
    expect(legacy.calls).toContain("gesture.play");

    expect((yield* legacy.look).rig).toMatchObject({
      head_yaw: 12,
      ear_flatten: 0.6,
      lids: 0.12,
    });
  })
);

it.live("replacing a timer queues a full return to idle, not a partial undo", () =>
  Effect.gen(function* checkLegacyTtl() {
    const legacy = makeLegacyRat();
    const { driver } = yield* connect({ handler: legacy.handler });

    yield* driver.set({
      patch: { eyes: { blink_l: 1, blink_r: 1 } },
      ttl_ms: 1500,
    });

    expect(yield* legacy.look).toMatchObject({
      rig: { lids: 1 },
      cues: [
        {
          t: 1.5,
          command: "expression.apply",
          params: { preset: "eye-contact" },
        },
      ],
    });

    yield* driver.set({ patch: { body: { head_yaw_deg: 5 } }, ttl_ms: 500 });

    expect((yield* legacy.look).cues).toEqual([
      { t: 0.5, command: "expression.apply", params: { preset: "eye-contact" } },
    ]);
  })
);

it.live("an older ratcam on air keeps the same on-air rules", () =>
  Effect.gen(function* checkLegacyAir() {
    const legacy = makeLegacyRat({ running: true, mouth: 0.5 });
    const { driver } = yield* connect({ handler: legacy.handler });

    const held = yield* driver.set({ patch: { body: { head_yaw_deg: 45 } } });

    expect(held).toMatchObject({
      on_air: true,
      ends_ms: 8000,
      clamped: [{ control: "body.head_yaw_deg", asked: 45, used: 20 }],
    });

    expect(
      yield* Effect.all([
        tagOf(driver.set({ patch: { mouth: { jaw_open: 0.3 } } })),
        tagOf(driver.set({ patch: { lighting: { bg_mode: "chroma" } } })),
        tagOf(
          driver.choreograph({
            steps: [{ at_ms: 0, patch: { mouth: { jaw_open: 0.3 } } }],
          })
        ),
      ])
    ).toEqual(["LipsyncGuarded", "OnAirGuarded", "LipsyncGuarded"]);
  })
);

it.live("an older ratcam plays a routine on its own clock", () =>
  Effect.gen(function* checkLegacyRoutine() {
    const legacy = makeLegacyRat();
    const { driver } = yield* connect({ handler: legacy.handler });

    const receipt = yield* driver.choreograph({
      steps: [
        { at_ms: 0, patch: { body: { head_roll_deg: 9 } }, ease_ms: 0 },
        {
          at_ms: 800,
          ease_ms: 0,
          release: ["body.head_roll_deg"],
          patch: { arms: { left: { plant: 1 } } },
        },
      ],
    });

    expect(receipt).toMatchObject({
      server: "legacy",
      settles_ms: 800,
      unsupported: ["arms.left.plant"],
    });

    expect((yield* legacy.look).cues).toEqual([
      { t: 0, command: "rig.set", params: { head_roll: 9 } },
      { t: 0.8, command: "rig.set", params: { head_roll: 0 } },
      {
        t: 0.8,
        command: "expression.apply",
        params: { preset: "eye-contact" },
      },
    ]);
  })
);

it.live("a named release preserves a head turn landing just after the playback read", () =>
  Effect.gen(function* () {
    const legacy = makeLegacyRat();
    const { driver } = yield* connect({
      handler: (method, params) => legacy.handler(method, params).pipe(
        Effect.tap(() => method === "state.dump"
          ? legacy.handler("rig.set", { head_yaw: 15 })
          : Effect.void)
      ),
    });
    yield* driver.set({ patch: { eyes: { blink: 0.8 } } });
    yield* driver.choreograph({ steps: [
      { at_ms: 500, patch: { body: { head_yaw_deg: 15 } } },
    ] });
    yield* driver.release({ controls: ["eyes"] });
    expect((yield* legacy.look).rig).toMatchObject({ head_yaw: 15, lids: 0.12 });
    expect((yield* legacy.look).cues).not.toHaveLength(0);
  })
);

it.live("an older ratcam releases back to its live eye-contact pose", () =>
  Effect.gen(function* checkLegacyRelease() {
    const legacy = makeLegacyRat();
    const { driver } = yield* connect({ handler: legacy.handler });

    yield* driver.set({
      patch: { body: { head_yaw_deg: 20 }, expressions: { bruxing: 0.8 } },
    });

    const { held } = yield* driver.state({});

    expect(held.map(({ control }) => control)).toEqual([
      "body.head_yaw_deg",
      "expressions.bruxing",
    ]);

    yield* driver.release({ controls: ["body.head_yaw_deg"] });

    expect(yield* legacy.look).toMatchObject({
      preset: null,
      rig: { head_yaw: 0, bruxing: 0.8 },
    });

    yield* driver.release({ controls: ["expressions.bruxing"] });
    expect((yield* legacy.look).preset).toBe("eye-contact");
    expect((yield* driver.state({})).held).toEqual([]);

    yield* driver.set({ patch: { body: { head_yaw_deg: 20 } } });
    yield* driver.panicReset;

    expect(yield* legacy.look).toMatchObject({
      preset: "eye-contact",
      rig: { head_yaw: 0 },
      cues: [],
    });

    expect((yield* driver.state({})).held).toEqual([]);
  })
);

it.live("an older ratcam refuses what it can't do safely", () =>
  Effect.gen(function* checkLegacyRefusals() {
    const legacy = makeLegacyRat();
    const { driver } = yield* connect({ handler: legacy.handler });

    expect(
      yield* Effect.all([
        tagOf(driver.set({ patch: { eyes: { blink_l: 1 } } })),
        tagOf(
          driver.set({ patch: { body: { head_yaw_deg: 5 } }, if_revision: 3 })
        ),
        tagOf(
          driver.batch({
            commands: [
              {
                command: "puppet.set",
                params: { patch: { eyes: { blink_l: 1 } } },
              },
            ],
          })
        ),
      ])
    ).toEqual([
      "UnsupportedByServer",
      "UnsupportedByServer",
      "UnsupportedByServer",
    ]);

    expect(yield* legacy.look).toMatchObject({
      preset: "eye-contact",
      rig: { head_yaw: 0, lids: 0.12 },
    });

    const { controls } = yield* driver.schema;

    expect(
      controls.find(({ path }) => path === "eyes.pupil_l")?.supported
    ).toBe(false);
  })
);

it("finds the same socket ratcam does", () => {
  const place = { runtimeDir: "/run/user/1", tmpDir: "/var/t/", user: "rat" };

  expect([
    socketPathOf({ ...place, socket: "/x.sock" }, "linux"),
    socketPathOf(place, "linux"),
    socketPathOf({ tmpDir: "/var/t/", user: "rat" }, "darwin"),
    socketPathOf({ tmpDir: "/var/t/", user: "rat" }, "linux"),
  ]).toEqual([
    "/x.sock",
    "/run/user/1/ratcam/td.sock",
    "/var/t/ratcam/td.sock",
    "/tmp/ratcam-rat/td.sock",
  ]);
});

it.effect("only local sockets are accepted", () =>
  Effect.gen(function* () {
    expect(yield* tagOf(parseEndpoint("tcp://localhost:9"))).toBe("InvalidEndpoint");
    expect(yield* parseEndpoint("unix:///run/td.sock")).toEqual(
      Endpoint.cases.Unix.make({ path: "/run/td.sock" })
    );
  })
);
