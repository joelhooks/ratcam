import { NodeServices } from "@effect/platform-node";
import { expect, it } from "@effect/vitest";
import { Effect, FileSystem, Layer } from "effect";

import {
  layerCodeModeSandbox,
  puppetNotes,
  ratcamExecute,
} from "../src/codemode.js";
import { RatcamDriver } from "../src/driver.js";
import { BadReply, RatcamTimeout, SocketClosed } from "../src/errors.js";
import { curiousRoutine, examples } from "../src/examples.js";
import { makeFakeRat } from "../src/fake.js";
import type { FakeRat } from "../src/fake.js";
import { CurrentAirMode, layerGrant } from "../src/safety.js";
import type { AirMode, Grant } from "../src/safety.js";
import { searchPuppet } from "../src/search.js";

const sandbox = layerCodeModeSandbox.pipe(Layer.provide(NodeServices.layer));

const execute = (
  fake: FakeRat,
  code: string,
  { grant = "produce", mode = "live" }: { grant?: Grant; mode?: AirMode } = {}
) =>
  ratcamExecute.capability
    .handler({ code })
    .pipe(
      Effect.provide(
        Layer.mergeAll(
          fake.layer,
          layerGrant(grant),
          Layer.succeed(CurrentAirMode, mode),
          sandbox
        )
      )
    );

it.live("plays a routine, reads the state, decides, then lets go", () =>
  Effect.gen(function* checkRoutine() {
    const fake = makeFakeRat();

    const run = yield* execute(
      fake,
      `const { settles_ms } = await puppet.choreograph([
        { at: 0, pose: { easeMs: 200, ears: { left: { perk: 1 } }, eyes: { gaze: "lens", pupil: 0.85 } } },
        { at: 400, pose: { easeMs: 200, arms: { left: { target: [22, -16, 28], hand: "point" }, right: { plant: 1 } } } },
        { at: 900, pose: { easeMs: 100, eyes: { blinkL: 1 }, mouth: { smirkL: 0.7 } } },
      ], { hold: true });
      await puppet.wait(settles_ms);
      const posed = await puppet.state();
      const valueOf = (name) => posed.held.find(({ control }) => control === name)?.value;
      const seen = { perk: valueOf("ears.left.perk"), left: valueOf("eyes.blink_l"), right: valueOf("eyes.blink_r") ?? "live", index: valueOf("arms.left.index") };
      const shape = posed.voice ? "wait" : "oh";
      if (shape === "oh") await puppet.pose({ easeMs: 0, mouth: { oh: 0.6 } });
      const { controls } = await puppet.release(["arms.left", "eyes.blinkL", "mouth.smirkL"], { easeMs: 400 });
      await puppet.wait(400);
      const after = (await puppet.state()).held.map(({ control }) => control);
      const home = await puppet.release({ easeMs: 100 });
      await puppet.wait(home.settles_ms);
      const idle = await puppet.state();
      return {
        seen, shape, released: controls.length,
        kept: after.includes("ears.left.perk") && after.includes("arms.right.pose"),
        armFree: !after.some((name) => name.startsWith("arms.left")),
        idle: idle.held.length,
      };`
    );

    expect(run.result).toEqual({
      seen: { perk: "1", left: "1", right: "live", index: "-1" },
      shape: "oh",
      released: 10,
      kept: true,
      armFree: true,
      idle: 0,
    });

    expect(run.toolCalls).toHaveLength(10);
  })
);

it.live(
  "every published example runs, on and off air, and leaves nothing",
  () =>
    Effect.forEach(
      [true, false].flatMap((onAir) =>
        examples.map((example) => ({ ...example, onAir }))
      ),
      Effect.fnUntraced(function* runExample({ name, code, onAir }) {
        const fake = makeFakeRat({ onAir });
        yield* execute(fake, code, { grant: "perform" });
        yield* fake.advance(9000);

        expect({
          name,
          held: (yield* fake.driver.state({})).held,
        }).toEqual({ name, held: [] });
      })
    )
);

it.effect("the routine guide shows the routine this suite runs", () =>
  Effect.gen(function* checkReadme() {
    const files = yield* FileSystem.FileSystem;
    const readme = yield* files.readFileString("routine.md");

    expect(readme).toContain(curiousRoutine.code);
  }).pipe(Effect.provide(NodeServices.layer))
);

it.live("the documented routine reads his voice before it touches the mouth", () =>
  Effect.gen(function* checkExampleResult() {
    const quiet = makeFakeRat({ onAir: true });

    expect((yield* execute(quiet, curiousRoutine.code)).result).toEqual({
      ms: 2170,
      voice: false,
      waved: true,
    });

    expect(quiet.calls).toContain("puppet.set");

    const talking = makeFakeRat({ onAir: true });
    yield* talking.speak(0.6);

    expect((yield* execute(talking, curiousRoutine.code)).result).toEqual({
      ms: 2170,
      voice: true,
      waved: true,
    });

    expect(talking.calls).not.toContain("puppet.set");
  })
);

it.live("a program can catch each guard by name and recover", () =>
  Effect.gen(function* checkRecovery() {
    const fake = makeFakeRat({ onAir: true });
    yield* fake.speak(0.8);

    const run = yield* execute(
      fake,
      `const tags = [];
      const attempt = async (run) => { try { await run(); } catch (error) { tags.push(error._tag); } };
      await attempt(() => puppet.pose({ mouth: { aa: 1 } }));
      await attempt(() => puppet.live({ mouth_gain: 0 }));
      await attempt(() => puppet.outfit("Studio"));
      await attempt(() => puppet.pose({ arms: { left: { target: [22, -16, 20] } }, allowProgramChange: true }));
      await attempt(() => puppet.release(["ears.lefty"]));
      await attempt(() => puppet.pose({ revision: 40, eyes: { blink: 1 } }));
      await puppet.pose({ mouth: { smirkR: 1 }, eyes: { blink: 1 }, arms: { left: { pose: "waving" } } });
      const { settles_ms } = await puppet.panicReset();
      await attempt(() => puppet.pose({ eyes: { blink: 1 } }));
      await puppet.wait(settles_ms);
      return { tags, held: (await puppet.state()).held.length };`
    );

    expect(run.result).toEqual({
      tags: [
        "LipsyncGuarded",
        "LipsyncGuarded",
        "OnAirGuarded",
        "NotClearedForAir",
        "InvalidPose",
        "RevisionConflict",
        "PanicHold",
      ],
      held: 0,
    });
  })
);

it.live(
  "only the host's studio mode clears free arms on a running camera",
  () =>
    Effect.gen(function* checkStudio() {
      const code =
        "return (await puppet.pose({ arms: { left: { target: [22, -16, 20] } } })).controls;";

      const studio = yield* execute(makeFakeRat({ onAir: true }), code, {
        mode: "studio",
      });

      expect(studio.result).toEqual(["arms.left.target_mm"]);

      expect(
        yield* Effect.flip(execute(makeFakeRat({ onAir: true }), code))
      ).toMatchObject({ kind: "ToolFailure", tag: "NotClearedForAir" });
    })
);

it.live("failures say what to do", () =>
  Effect.gen(function* checkFailures() {
    const talking = makeFakeRat();
    yield* talking.speak(1);

    const guarded = yield* Effect.flip(
      execute(talking, "await puppet.pose({ mouth: { oh: 1 } });")
    );

    expect(guarded).toMatchObject({
      _tag: "ExecuteError",
      tag: "LipsyncGuarded",
      toolCalls: ["puppet.pose"],
    });

    expect(guarded.message).toContain("overrideLipsync: true");

    const typo = yield* Effect.flip(
      execute(makeFakeRat(), "await puppet.pose({ eyes: { blinkLeft: 1 } });")
    );

    expect(typo).toMatchObject({ kind: "InvalidToolInput" });
    expect(typo.message).toContain("blinkLeft");

    const syntax = yield* Effect.flip(
      execute(makeFakeRat(), "const a = 1;\nconst b = ;\nreturn a;")
    );

    expect(syntax).toMatchObject({ kind: "ParseError", line: 2 });
  })
);

it.live("release reports the rat's holds and accepts long eases outside a routine", () =>
  Effect.gen(function* () {
    for (const options of ["", "{easeMs:61000}"]) {
      const rat = makeFakeRat({ onAir: true });
      yield* rat.driver.set({ patch: { body: { head_yaw_deg: 10 } } });
      const run = yield* execute(rat, `return (await puppet.release(${options})).controls`, { grant: "perform" });
      expect(run.result).toEqual(["body.head_yaw_deg"]);
    }
  })
);

for (const error of [
  RatcamTimeout.after("fit.equip", 100),
  new SocketClosed({ method: "fit.equip", message: "Closed before reply" }),
  BadReply.from("fit.equip", "invalid JSON"),
]) {
  it.live(`caught ${error._tag} still warns once per tool on a later failure`, () =>
    Effect.gen(function* () {
      const rat = makeFakeRat();
      const layer = Layer.succeed(RatcamDriver, {
        ...rat.driver, equip: () => Effect.fail(error),
      });
      const failure = yield* Effect.flip(execute({ ...rat, layer }, `
        for (let i = 0; i < 3; i++) {
          try { await puppet.equip("hat.wizard") } catch {}
        }
        throw new Error("later failure")
      `));
      expect(failure.message).toContain("later failure");
      expect(failure.message).toContain("Calls sent to tools: ratcam.fit_equip. Changes may have landed");
    })
  );
}

it.live("a cut-off program identifies changes that may have landed", () =>
  Effect.gen(function* () {
    const failure = yield* Effect.flip(execute(makeFakeRat(), 'await puppet.equip("hat.wizard"); while (true) {}'));
    expect(failure.message).toContain("ratcam.fit_equip");
    expect(failure.message).toContain("may have landed");
    expect(failure.message).toContain("rig.inspect");
  }), 10_000
);

it.live("perform cannot authorize a future routine slot with a guessed revision", () =>
  Effect.gen(function* () {
    const rat = makeFakeRat();
    const failure = yield* Effect.flip(execute(rat,
      'await puppet.choreograph([{at:0,pose:{eyes:{blink:1}}}],{revision:1})', { grant: "perform" }));
    expect(failure.message).toMatch(/revision/iu);
    expect(rat.calls).not.toContain("puppet.choreograph");
  })
);

it.live("each grant stops where it should", () =>
  Effect.gen(function* checkGrants() {
    const denied = yield* Effect.flip(execute(makeFakeRat(),
      'await puppet.equip("hat.wizard", { allowProgramChange: true })', { grant: "perform" }));
    expect(denied.message).toContain("RATCAM_GRANT=produce");
    expect(denied.message).not.toContain("may have landed");

    const observer = yield* Effect.flip(execute(makeFakeRat(), "await puppet.panicReset()", { grant: "observe" }));
    expect(observer.message).toContain("RATCAM_GRANT=perform");

    const attempt = (grant: Grant, code: string) =>
      execute(makeFakeRat(), code, { grant }).pipe(
        Effect.as("allowed"),
        Effect.catchTag("ExecuteError", ({ kind }) => Effect.succeed(kind))
      );

    const blink = "await puppet.pose({ eyes: { blink: 1 } })";

    expect(
      yield* Effect.all({
        observeReads: attempt("observe", "await puppet.state()"),
        observeMoves: attempt("observe", blink),
        performMoves: attempt("perform", blink),
        performPanics: attempt("perform", "await puppet.panicReset()"),
        performDresses: attempt("perform", 'await puppet.equip("hat")'),
        performTakesMouth: attempt(
          "perform",
          "await puppet.pose({ mouth: { oh: 1 }, overrideLipsync: true })"
        ),
        performTakesProgramme: attempt(
          "perform",
          "await puppet.choreograph([{ at: 0, pose: { camera: { zoom: 1.2 } } }], { allowProgramChange: true })"
        ),
        performRawFlag: attempt(
          "perform",
          "await puppet.set({ patch: { camera: { zoom: 1.2 } }, allow_program_change: true })"
        ),
        produceDresses: attempt("produce", 'await puppet.equip("hat")'),
      })
    ).toEqual({
      observeReads: "allowed",
      observeMoves: "PermissionDenied",
      performMoves: "allowed",
      performPanics: "allowed",
      performDresses: "PermissionDenied",
      performTakesMouth: "PermissionDenied",
      performTakesProgramme: "PermissionDenied",
      performRawFlag: "PermissionDenied",
      produceDresses: "allowed",
    });
  })
);

it.live("every control search finds has a use line that runs", () =>
  Effect.gen(function* checkUseLines() {
    const entries = searchPuppet("control", 1000).matches.filter(
      ({ kind }) => kind === "control"
    );

    expect(entries.length).toBeGreaterThan(110);

    const lines = entries.map(
      ({ name, use }) =>
        `await ${use}.catch((error) => bad.push(${JSON.stringify(name)} + ": " + error.message));`
    );

    const run = yield* execute(
      makeFakeRat(),
      `const bad = [];\n${lines.join("\n")}\nreturn bad;`
    );

    expect(run.result).toEqual([]);
  })
);

it("search finds the right thing first, without inventing readiness", () => {
  const first = (query: string) => {
    const [match] = searchPuppet(query).matches;

    return match === undefined
      ? undefined
      : [match.name, match.status, match.on_air_cleared];
  };

  expect({
    point: first("hand point"),
    waving: first("arm waving"),
    target: first("left target"),
    blink: first("eyes blink"),
    thumb: first("left thumb"),
    panic: first("panic"),
    zoom: first("zoom"),
    voice: first("lip-sync voice"),
    routine: first("choreograph"),
  }).toEqual({
    point: ["hand point", undefined, undefined],
    waving: ["arm pose waving", undefined, undefined],
    target: ["arms.left.target", undefined, undefined],
    blink: ["eyes.blink", undefined, undefined],
    thumb: ["arms.left.thumb", undefined, undefined],
    panic: ["puppet.panic_reset", undefined, undefined],
    zoom: ["camera.zoom", undefined, undefined],
    voice: ["voice lip-sync guard", undefined, undefined],
    routine: ["puppet.choreograph", undefined, undefined],
  });

  const wink = searchPuppet("wink").matches.map(({ name }) => name);
  expect(wink).toEqual(expect.arrayContaining(["wink", "eyes.blinkL"]));
  expect(searchPuppet("zebra crossing").matches).toEqual([]);
});

it("search and the tool notes stay small", () => {
  expect(
    JSON.stringify(searchPuppet("left hand finger").matches).length
  ).toBeLessThan(4000);

  expect(puppetNotes.join("\n\n").length).toBeLessThanOrEqual(2048);
});

it("search pages through every match once", () => {
  const collect = (offset = 0): readonly string[] => {
    const { matches, next } = searchPuppet("left", 7, offset);
    const names = matches.map(({ name, kind }) => `${kind} ${name}`);

    return next === null ? names : [...names, ...collect(next.offset)];
  };

  const all = collect();
  expect(new Set(all).size).toBe(all.length);
  expect(all.length).toBe(searchPuppet("left").total);
});
