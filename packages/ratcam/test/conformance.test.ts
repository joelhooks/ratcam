import { expect, it } from "@effect/vitest";
import { Effect, Schema } from "effect";

import { PuppetVectors, runPuppetVectors } from "../src/conformance.js";
import { makeSocketDriver } from "../src/driver.js";
import { makeFakeRat } from "../src/fake.js";
import { Endpoint } from "../src/rpc.js";
import vectors from "../vectors/puppet.v1.json" with { type: "json" };
import { puppetHandler } from "./support/handlers.js";
import { startTdServer } from "./support/td-server.js";

const decodeVectors = Schema.decodeUnknownEffect(PuppetVectors, {
  onExcessProperty: "error",
});

const passed = (cases: readonly { readonly id: string }[]) =>
  cases.map(({ id }) => ({ id, failures: [] }));

it.effect("every vector passes on the in-memory simulator", () =>
  Effect.gen(function* checkSimulator() {
    const suite = yield* decodeVectors(vectors);

    const results = yield* runPuppetVectors(suite, () =>
      Effect.sync(() => makeFakeRat())
    );

    expect(results).toEqual(passed(suite.cases));
  })
);

it.live("every vector passes through a real Unix socket", () =>
  Effect.gen(function* checkSocket() {
    const suite = yield* decodeVectors(vectors);

    const results = yield* runPuppetVectors(
      suite,
      Effect.fnUntraced(function* openSocket() {
        const fake = makeFakeRat();
        const { path } = yield* startTdServer({ handler: puppetHandler(fake) });

        return {
          ...fake,
          driver: makeSocketDriver({
            endpoint: Endpoint.cases.Unix.make({ path }),
            timeoutMs: 5000,
          }),
        };
      })
    );

    expect(results).toEqual(passed(suite.cases));
  })
);
