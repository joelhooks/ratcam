import { NodeServices } from "@effect/platform-node";
import { expect, it } from "@effect/vitest";
import { Effect, FileSystem, Schedule } from "effect";
import { ChildProcess, ChildProcessSpawner } from "effect/process";

import { makeSocketDriver } from "../src/driver.js";
import { Endpoint, callRpc } from "../src/rpc.js";

const { RATCAM_BIN } = process.env;

const today = RATCAM_BIN ?? "";

const startRatcam = Effect.fn("Test.startRatcam")(function* startRatcam(
  binary: string
) {
  const files = yield* FileSystem.FileSystem;
  const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
  const folder = yield* files.makeTempDirectoryScoped({ prefix: "rat-" });
  const path = `${folder}/td.sock`;

  yield* spawner.spawn(
    ChildProcess.make(
      binary,
      [
        "live",
        "--size",
        "320x180",
        "--fps",
        "15",
        "--port",
        "0",
        "--data-dir",
        folder,
      ],
      {
        env: {
          XDG_RUNTIME_DIR: folder,
          RATCAM_SOCKET: path,
          HOME: folder,
        },
        extendEnv: false,
      }
    )
  );

  const wire = {
    endpoint: Endpoint.cases.Unix.make({ path }),
    timeoutMs: 5000,
  };

  const driver = makeSocketDriver({ ...wire, snapshotDir: folder });

  yield* driver.status.pipe(
    Effect.retry({ schedule: Schedule.spaced("100 millis"), times: 80 })
  );

  return { driver, files, wire };
});

it.live.runIf(today !== "")(
  "drives today's ratcam, which has no puppet commands",
  () =>
    Effect.gen(function* checkToday() {
      const { driver, files } = yield* startRatcam(today);

      const schema = yield* driver.schema;
      expect(schema.server).toBe("legacy");
      expect(schema.policy).toBeUndefined();
      expect(schema.controls.find(c => c.path === "body.head_yaw_deg")?.supported).toBe(true);
      expect(schema.controls.find(c => c.path === "eyes.pupil_l")?.supported).toBe(false);
      expect(schema.controls.every(c => c.status === undefined && c.on_air_cleared === undefined)).toBe(true);
      expect(yield* driver.status).toMatchObject({
        running: true,
        on_air: true,
        width: 320,
        height: 180,
      });

      const heldNow = Effect.map(driver.state({}), ({ held }) =>
        Object.fromEntries(held.map(({ control, value }) => [control, value]))
      );

      const receipt = yield* driver.set({
        patch: {
          body: { head_yaw_deg: 15 },
          eyes: { gaze_target: "lens", blink_l: 1, blink_r: 1, pupil_l: 0.9 },
        },
        ttl_ms: 700,
      });

      expect(receipt).toMatchObject({
        server: "legacy",
        ends_ms: 700,
        unsupported: ["eyes.pupil_l"],
      });

      expect(yield* heldNow).toMatchObject({
        "body.head_yaw_deg": "15",
        "eyes.blink_l": "1",
      });

      const still = yield* driver.snapshot({ name: "pose", view: "persp" });

      expect(Number((yield* files.stat(still.path)).size)).toBeGreaterThan(
        1000
      );

      yield* driver.wait(1200);
      expect(yield* heldNow).toEqual({});

      const routine = yield* driver.choreograph({
        steps: [
          { at_ms: 0, patch: { body: { head_roll_deg: 12 } } },
          {
            at_ms: 1500,
            ease_ms: 1500,
            patch: { body: { head_roll_deg: -12 } },
          },
        ],
      });

      expect(routine).toMatchObject({ server: "legacy", settles_ms: 3000 });
      yield* driver.wait(300);
      expect((yield* heldNow)["body.head_roll_deg"]).toBe("12");
      yield* driver.wait(1300);
      expect((yield* heldNow)["body.head_roll_deg"]).toBe("-12");
      yield* driver.wait(1700);
      expect((yield* heldNow)["body.head_roll_deg"]).toBeUndefined();

      yield* driver.set({ patch: { body: { head_yaw_deg: 18 } } });
      yield* driver.panicReset;
      expect((yield* heldNow)["body.head_yaw_deg"]).toBeUndefined();

      expect(
        yield* Effect.flip(driver.equip({ id: "hat.nope" }))
      ).toMatchObject({
        _tag: "RatcamRejected",
        code: "not_found",
        hint: "fits.list shows every item id",
      });
    }).pipe(Effect.scoped, Effect.provide(NodeServices.layer)),
  20_000
);

it.live.runIf(today !== "")("on air, only full releases lower the built-in paws", () =>
  Effect.gen(function* () {
    const { driver, wire } = yield* startRatcam(today);
    expect((yield* driver.status).on_air).toBe(true);
    const raised = { arm_l_raise: 0.75, arm_r_raise: 1, show_arms: false };
    const state = callRpc(wire, "state.dump", {});

    const stopRoutine = driver.choreograph({ steps: [{ at_ms: 0, release: ["all"] }] }).pipe(
      Effect.andThen(driver.wait(300))
    );
    for (const clear of [driver.reset({}), driver.panicReset, driver.release({}), driver.release({ controls: ["all"] }), stopRoutine]) {
      yield* callRpc(wire, "rig.set", raised);
      yield* driver.release({ controls: ["body.head_yaw_deg"] });
      expect(yield* state).toMatchObject({ rig: raised });
      yield* clear;
      expect(yield* state).toMatchObject({
        preset: "eye-contact",
        rig: { arm_l_raise: 0, arm_r_raise: 0, show_arms: false },
      });
    }
  }).pipe(Effect.scoped, Effect.provide(NodeServices.layer)),
  15_000
);

it.live.runIf(today !== "")("overlapping holds, interruptions and gaze all return to idle on the public feed", () =>
  Effect.gen(function* () {
    const { driver, wire } = yield* startRatcam(today);
    const other = makeSocketDriver(wire);
    const yaw = (degrees: number, ttl_ms?: number) => driver.set({
      patch: { body: { head_yaw_deg: degrees } }, ...(ttl_ms === undefined ? {} : { ttl_ms }),
    });
    const ears = (ttl_ms?: number) => other.set({
      patch: { ears: { both: { back: 0.6 } } }, ...(ttl_ms === undefined ? {} : { ttl_ms }),
    });
    const idle = Effect.gen(function* () {
      expect((yield* driver.state({})).held).toEqual([]);
    });
    const afterTimer = Effect.andThen(driver.wait(1350), idle);
    yield* yaw(15, 1000);
    yield* driver.wait(400);
    expect((yield* ears(1000)).notes.join(" ")).toContain("short pose");
    yield* afterTimer;

    yield* yaw(15, 1000);
    yield* driver.wait(400);
    yield* yaw(-10, 1000);
    yield* afterTimer;

    expect((yield* yaw(15)).ends_ms).toBe(8000);
    yield* driver.wait(1000);
    expect((yield* ears()).ends_ms).toBe(8000);
    yield* driver.wait(8500);
    yield* idle;

    yield* Effect.all([yaw(15, 1000), ears(1000)], { concurrency: 2 });
    yield* afterTimer;

    yield* driver.choreograph({ steps: [
      { at_ms: 0, patch: { body: { head_roll_deg: 9 } } },
      { at_ms: 1100, patch: { body: { head_roll_deg: -9 } } },
    ], hold: true });
    yield* driver.wait(300);
    expect((yield* driver.state({})).held.length).toBeGreaterThan(0);
    yield* ears(500);
    yield* afterTimer;

    const gaze = yield* driver.set({ patch: { eyes: { gaze_target: { world: [1, 1, 2] } } }, ttl_ms: 500 });
    expect(gaze.ends_ms).toBe(500);
    yield* afterTimer;

    // One beat's expiry must not erase a later beat or stop the queue.
    yield* driver.choreograph({ steps: [
      { at_ms: 0, patch: { eyes: { blink: 1 } }, ttl_ms: 300 },
      { at_ms: 100, patch: { body: { head_yaw_deg: 15 } } },
      { at_ms: 3000, patch: { body: { head_roll_deg: 3 } } },
    ], hold: true });
    yield* driver.wait(900);
    const halfway = (yield* driver.state({})).held;
    expect(halfway.some(h => h.control === "body.head_yaw_deg" && h.value === "15")).toBe(true);
    expect(halfway.some(h => h.control.startsWith("eyes.blink"))).toBe(false);
    yield* driver.wait(2400);
    expect((yield* driver.state({})).held.some(h => h.control === "body.head_roll_deg" && h.value === "3")).toBe(true);
    yield* driver.reset({});

    yield* driver.choreograph({ steps: [
      { at_ms: 0, patch: { eyes: { blink: 1 } } },
      { at_ms: 1000, patch: { body: { head_yaw_deg: 15 } } },
    ], hold: true });
    yield* driver.wait(300);
    yield* driver.release({ controls: ["eyes"] });
    yield* driver.wait(1100);
    expect((yield* driver.state({})).held.some(h => h.control === "body.head_yaw_deg")).toBe(true);
    yield* driver.reset({});

    const green = yield* driver.set({ patch: { lighting: { bg_mode: "chroma" } }, allow_program_change: true });
    expect(green.ends_ms).toBeNull();
    expect(green.notes.join(" ")).not.toContain("8000");

    for (const direction of [1, -1]) {
      for (let i = 0; i < 2; i++) {
        const result = yield* driver.set({ mode: "additive", patch: { body: { head_yaw_deg: 30 * direction } } });
        expect(result.clamped[0]?.used).toBe(direction * 20);
      }
      yield* driver.release({ controls: ["all"] });
    }

    for (const controls of [["arms.left", "eyes"], ["all"]]) {
      yield* driver.set({ patch: { eyes: { blink: 1 } } });
      yield* driver.release({ controls, ease_ms: 400 });
      yield* idle;
    }
    yield* yaw(15);
    yield* driver.choreograph({ steps: [{ at_ms: 0, release: ["body"] }] });
    yield* driver.wait(500);
    yield* idle;
    expect((yield* Effect.flip(driver.release({ controls: ["stage"] })))._tag).toBe("UnsupportedByServer");
  }).pipe(Effect.scoped, Effect.provide(NodeServices.layer)),
  45_000
);
