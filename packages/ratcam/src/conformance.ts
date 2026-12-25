import { invokerFor } from "@rat-stack/capability/code-mode/execute";
import { Effect, Match, Predicate, Schema } from "effect";

import { ratcamCapabilities } from "./capabilities.js";
import { RatcamDriver } from "./driver.js";
import type { RatcamDriverService } from "./driver.js";
import { layerGrant } from "./safety.js";

export const VectorStep = Schema.Union([
  Schema.Struct({
    do: Schema.Literal("call"),
    name: Schema.String,
    input: Schema.Json,
    returns: Schema.optionalKey(Schema.Json),
    fails: Schema.optionalKey(Schema.Json),
    noted: Schema.optionalKey(Schema.String),
  }),
  Schema.Struct({ do: Schema.Literal("advance"), ms: Schema.Natural }),
  Schema.Struct({ do: Schema.Literal("voice"), level: Schema.Finite }),
  Schema.Struct({ do: Schema.Literal("air"), on: Schema.Boolean }),
  Schema.Struct({
    do: Schema.Literal("see"),
    values: Schema.optionalKey(Schema.Record(Schema.String, Schema.Json)),
    state: Schema.optionalKey(Schema.Json),
    held: Schema.optionalKey(Schema.Array(Schema.String)),
  }),
]);

export const VectorNeeds = Schema.Literals(["wardrobe"]);

export const PuppetVector = Schema.Struct({
  id: Schema.String,
  proves: Schema.String,
  needs: Schema.optionalKey(Schema.Array(VectorNeeds)),
  steps: Schema.NonEmptyArray(VectorStep),
});

export const PuppetVectors = Schema.Struct({
  version: Schema.Literal(1),
  cases: Schema.NonEmptyArray(PuppetVector),
});

export type PuppetVector = typeof PuppetVector.Type;

export interface PuppetVectorHost {
  readonly driver: RatcamDriverService;
  readonly sample: Effect.Effect<Readonly<Record<string, unknown>>>;
  readonly advance: (ms: number) => Effect.Effect<void>;
  readonly speak: (level: number) => Effect.Effect<void>;
  readonly goOnAir: (on: boolean) => Effect.Effect<void>;
}

const tolerance = 2e-3;

const isNames = Schema.is(Schema.Array(Schema.String));

export const differences = (
  expected: unknown,
  actual: unknown,
  path = ""
): readonly string[] => {
  if (Predicate.isNumber(expected) && Predicate.isNumber(actual)) {
    return Math.abs(expected - actual) <= tolerance
      ? []
      : [`${path}: expected ${expected}, got ${actual}`];
  }

  if (Array.isArray(expected) && Array.isArray(actual)) {
    const [left, right] =
      isNames(expected) && isNames(actual)
        ? [expected.toSorted(), actual.toSorted()]
        : [expected, actual];

    return left.length === right.length
      ? left.flatMap((item, index) =>
          differences(item, right[index], `${path}[${index}]`)
        )
      : [
          `${path}: expected ${JSON.stringify(left)}, got ${JSON.stringify(right)}`,
        ];
  }

  if (Predicate.isObject(expected) && Predicate.isObject(actual)) {
    const found = new Map(Object.entries(actual));

    return Object.entries(expected).flatMap(([key, value]) =>
      differences(value, found.get(key), path === "" ? key : `${path}.${key}`)
    );
  }

  return expected === actual
    ? []
    : [
        `${path}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`,
      ];
};

type Step = typeof VectorStep.Type;

const checkCall = (
  { name, returns, fails, noted }: Extract<Step, { readonly do: "call" }>,
  outcome:
    | { readonly ok: true; readonly value: unknown }
    | { readonly ok: false; readonly error: unknown }
): readonly string[] => {
  if (!outcome.ok) {
    return fails === undefined
      ? [`${name} failed: ${JSON.stringify(outcome.error)}`]
      : differences(fails, outcome.error);
  }

  if (fails !== undefined) {
    return [`${name} should have failed`];
  }

  const missing =
    noted === undefined || JSON.stringify(outcome.value).includes(noted)
      ? []
      : [`${name} should say "${noted}": ${JSON.stringify(outcome.value)}`];

  return [...differences(returns ?? {}, outcome.value), ...missing];
};

const look = Effect.fnUntraced(function* look(
  { values, state, held }: Extract<Step, { readonly do: "see" }>,
  host: PuppetVectorHost
) {
  const sample = values === undefined ? {} : yield* host.sample;

  return yield* Effect.match(host.driver.state({}), {
    onFailure: ({ message }): readonly string[] => [message],
    onSuccess: (actual): readonly string[] => [
      ...differences(values ?? {}, sample),
      ...differences(state ?? {}, actual),
      ...differences(
        held ?? null,
        held === undefined
          ? null
          : [...new Set(actual.held.map(({ control }) => control))],
        "held"
      ),
    ],
  });
});

const runSteps = Effect.fnUntraced(function* runSteps(
  { steps }: PuppetVector,
  host: PuppetVectorHost
) {
  const invoke = yield* invokerFor(ratcamCapabilities);

  const failures = yield* Effect.forEach(
    steps,
    Effect.fnUntraced(function* runStep(step, index) {
      const found = yield* Match.value(step).pipe(
        Match.when({ do: "advance" }, ({ ms }) =>
          Effect.as(host.advance(ms), [])
        ),
        Match.when({ do: "voice" }, ({ level }) =>
          Effect.as(host.speak(level), [])
        ),
        Match.when({ do: "air" }, ({ on }) => Effect.as(host.goOnAir(on), [])),
        Match.when({ do: "call" }, (made) =>
          Effect.map(invoke(made.name, made.input), (outcome) =>
            checkCall(made, outcome)
          )
        ),
        Match.when({ do: "see" }, (seen) => look(seen, host)),
        Match.exhaustive
      );

      return found.map((problem) => `step ${index + 1}: ${problem}`);
    })
  );

  return failures.flat();
});

export const runPuppetVectors = Effect.fn("Ratcam.conformance.run")(
  function* runPuppetVectors<E, R>(
    { cases }: typeof PuppetVectors.Type,
    open: (vector: PuppetVector) => Effect.Effect<PuppetVectorHost, E, R>
  ) {
    const ids = new Set<string>();

    return yield* Effect.forEach(
      cases,
      Effect.fnUntraced(function* runVector(vector) {
        const duplicate = ids.has(vector.id);
        ids.add(vector.id);
        const host = yield* open(vector);

        const failures = yield* runSteps(vector, host).pipe(
          Effect.provideService(RatcamDriver, host.driver),
          Effect.provide(layerGrant("produce"))
        );

        return {
          id: vector.id,
          failures: duplicate ? ["duplicate id", ...failures] : failures,
        };
      }),
      { concurrency: 1 }
    );
  }
);
