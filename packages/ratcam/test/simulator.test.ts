import { expect, it } from "@effect/vitest";
import { Effect, Predicate, Schema } from "effect";

import { controls, patchLeaves } from "../src/controls.js";
import type { RatcamFailure } from "../src/errors.js";
import { makeFakeRat } from "../src/fake.js";
import { numbersOf, spanOf } from "../src/limits.js";
import { PuppetPatch } from "../src/puppet.js";

const between = (minimum: number, maximum: number) =>
  Schema.Finite.check(Schema.isBetween({ minimum, maximum }));

const Weight = between(0, 1);

const Millis = Schema.Int.check(
  Schema.isBetween({ minimum: 0, maximum: 2000 })
);

const speech = [
  "jaw_open",
  "viseme_aa",
  "viseme_ee",
  "viseme_oh",
  "viseme_th",
  "viseme_m",
  "viseme_b",
].map((name) => `mouth.${name}`);

const totalOf = (
  values: Readonly<Record<string, Schema.Json>>,
  paths: readonly string[]
) =>
  paths.reduce((sum, path) => {
    const value = values[path];

    return sum + (Predicate.isNumber(value) ? value : Number.NaN);
  }, 0);

it.effect.prop(
  "the mouth never spends more than 1, whatever is stacked on it",
  {
    first: Schema.Struct({
      jaw_open: Weight,
      viseme_aa: Weight,
      viseme_m: Weight,
    }),
    second: Schema.Struct({
      viseme_oh: Weight,
      viseme_ee: Weight,
      viseme_b: Weight,
      viseme_th: Weight,
    }),
    voice: Weight,
    elapsed: Millis,
  },
  ({ first, second, voice, elapsed }) =>
    Effect.gen(function* checkBudget() {
      const { driver, speak, advance, sample } = makeFakeRat();
      yield* driver.set({ patch: { mouth: first }, ease_ms: 500 });

      yield* driver.set({
        patch: { mouth: second },
        priority: 70,
        ease_ms: 300,
      });

      yield* speak(voice);
      yield* advance(elapsed);
      expect(totalOf(yield* sample, speech)).toBeLessThanOrEqual(1.0001);
    })
);

it.effect("matching side sweeps cannot pull the shared control below its air minimum", () =>
  Effect.gen(function* () {
    const { driver, advance, sample } = makeFakeRat({ onAir: true });
    yield* advance(250);
    yield* driver.set({
      patch: { whiskers: { sweep_l: -0.5, sweep_r: -0.5 } },
      mode: "additive", ease_ms: 700,
    });
    yield* advance(350);
    const values = yield* sample;
    expect(values["whiskers.sweep_l"]).toBeLessThan(0);
    expect(values["whiskers.sweep"]).toBe(0);
  })
);

it.effect.prop(
  "every value stays in the range in force while anything moves",
  {
    patch: PuppetPatch,
    additive: Schema.Boolean,
    onAir: Schema.Boolean,
    elapsed: Millis,
  },
  ({ patch, additive, onAir, elapsed }) =>
    Effect.gen(function* checkRanges() {
      const { driver, advance, sample } = makeFakeRat({ onAir });
      yield* advance(250);

      yield* Effect.ignore(
        driver.set({
          patch,
          ease_ms: 700,
          allow_program_change: true,
          ...(additive ? { mode: "additive" as const } : {}),
        })
      );

      yield* advance(elapsed);
      const values = yield* sample;

      const escaped = controls
        .filter(({ kind }) => kind === "number")
        .filter((control) =>
          (numbersOf(values[control.path] ?? null) ?? []).some(
            (value, index) => {
              const [low, high] = spanOf(control, index, onAir);

              return value < low - 1e-6 || value > high + 1e-6;
            }
          )
        )
        .map(({ path }) => path);

      expect(escaped).toEqual([]);
    })
);

it.effect.prop(
  "releasing or timing out always ends exactly where he started",
  { patch: PuppetPatch, ttl: Schema.Boolean },
  ({ patch, ttl }) =>
    Effect.gen(function* checkHome() {
      const { driver, advance, sample } = makeFakeRat();
      const before = yield* sample;

      yield* Effect.ignore(
        driver.set({
          patch,
          ease_ms: 200,
          ...(ttl ? { ttl_ms: 600 } : {}),
        })
      );

      yield* advance(600);

      if (!ttl) {
        yield* driver.release({ ease_ms: 200 });
      }

      yield* advance(467);
      expect(yield* sample).toEqual(before);
      expect((yield* driver.state({})).held).toEqual([]);
    })
);

it.effect.prop(
  "splitting the wait into frames never changes the pose",
  {
    frames: Schema.Array(
      Schema.Int.check(Schema.isBetween({ minimum: 1, maximum: 90 }))
    ).check(Schema.isMinLength(1), Schema.isMaxLength(30)),
  },
  ({ frames }) =>
    Effect.gen(function* checkFrames() {
      const play = Effect.fnUntraced(function* play(waits: readonly number[]) {
        const { driver, advance, sample } = makeFakeRat();

        yield* driver.choreograph({
          steps: [
            { at_ms: 13, patch: { body: { head_yaw_deg: 15 } } },
            {
              at_ms: 171,
              ease_ms: 90,
              patch: { body: { head_yaw_deg: -9 }, eyes: { blink_l: 1 } },
              ttl_ms: 77,
            },
            {
              at_ms: 700,
              mode: "additive",
              patch: { body: { head_yaw_deg: 3 } },
            },
          ],
        });

        yield* Effect.forEach(waits, advance, { discard: true });

        return yield* sample;
      });

      const total = frames.reduce((sum, frame) => sum + frame, 0);
      const [split, whole] = [yield* play(frames), yield* play([total])];

      const apart = Object.keys(whole).filter(
        (path) =>
          Math.abs(totalOf(whole, [path]) - totalOf(split, [path])) > 1e-6
      );

      expect(apart).toEqual([]);
    })
);

it.effect("one side moves without touching the other", () =>
  Effect.gen(function* checkSides() {
    const { driver, advance, sample } = makeFakeRat();
    const before = yield* sample;

    const patch = {
      eyes: { blink_l: 1, pupil_l: 0.9, squint_l: 0.4 },
      ears: { left: { perk: 1, flick: 0.5 } },
      arms: { left: { index: 1, pose: "lifted" as const } },
      whiskers: { fan_l: 0.7 },
    };

    yield* driver.set({ patch, ease_ms: 0 });
    yield* advance(180);
    const after = yield* sample;

    const changed = Object.keys(after).filter(
      (path) => JSON.stringify(after[path]) !== JSON.stringify(before[path])
    );

    expect(changed).toContain("arms.left.pose");
    const moved = patchLeaves(patch).map(([path]) => path);
    expect(moved.filter((path) => !changed.includes(path))).toEqual([]);
    expect(changed.filter((path) => !moved.includes(path))).toEqual([]);
  })
);

it.effect("nothing but a panic goes home in a snap on air", () =>
  Effect.gen(function* checkExits() {
    type Fake = ReturnType<typeof makeFakeRat>;

    const furthest = Effect.fnUntraced(function* furthest(
      onAir: boolean,
      exit: (driver: Fake["driver"]) => Effect.Effect<unknown, RatcamFailure>
    ) {
      const { driver, advance, sample } = makeFakeRat({ onAir });
      yield* advance(300);

      yield* driver.set({
        patch: {
          body: { head_yaw_deg: 15 },
          arms: { left: { pose: "waving" } },
        },
        ttl_ms: 60_000,
      });

      yield* advance(700);
      const yaw = Effect.map(sample, (at) =>
        totalOf(at, ["body.head_yaw_deg"])
      );
      let was = yield* yaw;
      let most = 0;
      yield* exit(driver);

      for (let ms = 0; ms < 600; ms += 1) {
        const now = yield* yaw;
        most = Math.max(most, was - now);
        was = now;
        yield* advance(1);
      }

      const { held } = yield* driver.state({});

      return { most, held };
    });

    const exits = [
      (driver: Fake["driver"]) => driver.reset({}),
      (driver: Fake["driver"]) => driver.reset({ ease_ms: 0 }),
      (driver: Fake["driver"]) => driver.release({}),
      (driver: Fake["driver"]) => driver.release({ ease_ms: 0 }),
      (driver: Fake["driver"]) =>
        driver.set({
          mode: "release",
          ease_ms: 0,
          patch: {
            body: { head_yaw_deg: 0 },
            arms: { left: { pose: "planted" } },
          },
        }),
      (driver: Fake["driver"]) =>
        driver.choreograph({
          steps: [{ at_ms: 0, ease_ms: 0, release: ["all"] }],
        }),
      (driver: Fake["driver"]) => driver.panicReset,
    ];

    for (const exit of exits) {
      const { most, held } = yield* furthest(true, exit);
      expect(most).toBeLessThan(0.38);
      expect(held).toEqual([]);
    }

    expect(
      (yield* furthest(false, (driver) => driver.reset({ ease_ms: 0 }))).most
    ).toBe(15);
  })
);
