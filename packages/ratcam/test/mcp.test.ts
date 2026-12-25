import { NodeServices } from "@effect/platform-node";
import { expect, it } from "@effect/vitest";
import { Effect, Schema, Stream } from "effect";
import { ChildProcess, ChildProcessSpawner } from "effect/process";

const Reply = Schema.fromJsonString(
  Schema.Struct({
    id: Schema.optionalKey(Schema.Int),
    result: Schema.optionalKey(Schema.Json),
    error: Schema.optionalKey(Schema.Json),
  })
);

const decodeReply = Schema.decodeUnknownEffect(Reply);

const call = (id: number, name: string, input: Schema.Json) => ({
  id,
  method: "tools/call",
  params: { name, arguments: input },
});

const requests = [
  {
    id: 1,
    method: "initialize",
    params: {
      protocolVersion: "2025-06-18",
      capabilities: {},
      clientInfo: { name: "test", version: "0" },
    },
  },
  { method: "notifications/initialized" },
  { id: 2, method: "tools/list", params: {} },
  call(3, "search", { query: "blink", limit: 3 }),
  call(4, "execute", {
    code: "await puppet.pose({ easeMs: 0, eyes: { blinkL: 1 } });\nconst { server, held } = await puppet.state();\nawait puppet.panicReset();\nreturn { server, held: held.map(({ control, value }) => [control, value]) };",
  }),
  call(5, "execute", {
    code: "await puppet.pose({ eyes: { blinkLeft: 1 } });",
  }),
  call(6, "execute", { code: 'await puppet.equip("audio.headphones");' }),
];

const wire = (messages: readonly object[]) => messages
  .map((request) => `${JSON.stringify({ jsonrpc: "2.0", ...request })}\n`)
  .join("");

const exchange = Effect.fnUntraced(function* exchange(args: string[], messages: readonly object[], count: number) {
    const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;

    const child = yield* spawner.spawn(
      ChildProcess.make(process.execPath, args, {
        env: { RATCAM_SIMULATE: "true" },
        extendEnv: false,
      })
    );

    yield* Stream.make(new TextEncoder().encode(wire(messages))).pipe(
      Stream.concat(Stream.never),
      Stream.run(child.stdin),
      Effect.forkScoped
    );

    return yield* Stream.decodeText(child.stdout).pipe(
      Stream.splitLines,
      Stream.filter((line) => line.trim() !== ""),
      Stream.mapEffect((line) => decodeReply(line)),
      Stream.filter(({ id }) => id !== undefined),
      Stream.take(count),
      Stream.runCollect
    );

});

it.live("direct MCP names excess fields even on commands with no input", () =>
  Effect.gen(function* () {
    const replies = yield* exchange(["dist/main.js", "mcp"], [
      ...requests.slice(0, 2),
      call(2, "puppet__panic_reset", { typo: true }),
      call(3, "puppet__panic_reset", {}),
      { id: 4, method: "tools/list", params: {} },
    ], 4);
    const listing = replies.find(r => r.id === 4)?.result;
    for (const name of ["puppet__panic_reset", "ratcam__live_status", "ratcam__gesture_release"]) {
      expect(listing).toMatchObject({ tools: expect.arrayContaining([expect.objectContaining({
        name, inputSchema: { type: "object", properties: {}, additionalProperties: false },
      })]) });
    }
    expect(replies.find(r => r.id === 2)?.error).toMatchObject({
      code: -32602, message: expect.stringContaining("typo"),
    });
    expect(replies.find(r => r.id === 3)?.result).toMatchObject({ isError: false });
  }).pipe(Effect.scoped, Effect.provide(NodeServices.layer))
);

it.live("the built server speaks MCP over stdio with two tools", () =>
  Effect.gen(function* checkServer() {
    const replies = yield* exchange(["dist/mcp.js"], requests, 6);
    const resultOf = (wanted: number) =>
      replies.find(({ id }) => id === wanted)?.result;

    expect(resultOf(2)).toMatchObject({
      tools: [
        { name: "search", annotations: { readOnlyHint: true } },
        { name: "execute", annotations: { readOnlyHint: false } },
      ],
    });

    expect(JSON.stringify(resultOf(3))).toContain("eyes.blinkL");

    expect(resultOf(4)).toMatchObject({
      structuredContent: {
        result: { server: "puppet", held: [["eyes.blink_l", "1"]] },
        toolCalls: ["puppet.pose", "puppet.state", "puppet.panic_reset"],
      },
    });

    expect(resultOf(5)).toMatchObject({ isError: true });
    expect(JSON.stringify(resultOf(5))).toContain("blinkLeft");
    expect(resultOf(6)).toMatchObject({ isError: true });
    expect(JSON.stringify(resultOf(6))).toContain("RATCAM_GRANT=produce");
  }).pipe(Effect.scoped, Effect.provide(NodeServices.layer))
);
