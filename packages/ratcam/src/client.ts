import { execFile } from "node:child_process";
import type { InputSchema, PlainSchema } from "@rat-stack/capability/define";
import { Context, Effect, Layer, Schema } from "effect";
import { BadReply, RatcamFailure, RatcamRejected, RatcamTimeout, RatcamUnreachable } from "./errors.js";
import { callRpc, type RpcOptions } from "./rpc.js";

const strict = { onExcessProperty: "error" } as const;
const reply = Schema.fromJsonString(Schema.Union([
  Schema.Struct({ target: Schema.Literal("headless"), result: Schema.Json }),
  Schema.Struct({ error: Schema.Struct({ code: Schema.String, message: Schema.String, hint: Schema.optionalKey(Schema.String) }) }),
]));

type Request = (name: string, params: Schema.Json) => Effect.Effect<Schema.Json, RatcamFailure>;
const headless = (binary: string, timeoutMs: number): Request => (name, params) => Effect.gen(function* () {
  const text = yield* Effect.callback<string, RatcamUnreachable>((resume) => {
    const child = execFile(binary, ["run", name, "--target", "headless", "--params", JSON.stringify(params)],
      { maxBuffer: 16 * 1024 * 1024 }, (err, stdout) => {
        // Command errors exit 1 but carry the same structured error on stdout.
        resume(err && !(err.code === 1 && stdout.length > 0)
          ? Effect.fail(new RatcamUnreachable({ method: name, message: `Cannot run ${binary}. Build ratcam-agent and set RATCAM_BIN.` }))
          : Effect.succeed(stdout));
      });
    return Effect.sync(() => { child.kill(); });
  }).pipe(Effect.timeoutOrElse({ duration: timeoutMs, orElse: () => Effect.fail(RatcamTimeout.after(name, timeoutMs)) }));
  const decoded = yield* Schema.decodeUnknownEffect(reply, strict)(text).pipe(Effect.mapError(e => BadReply.from(name, e.message)));
  if ("error" in decoded) {
    const { code, message, hint } = decoded.error;
    return yield* RatcamRejected.because(name, code, message, hint);
  }
  return decoded.result;
});

export function decodeInput(name: string, schema: InputSchema, input: unknown) {
  // An empty Struct accepts any non-null value even with onExcessProperty.
  const decoder = Object.keys(schema.fields).length ? schema : Schema.Record(Schema.String, Schema.Never);
  return Schema.decodeUnknownEffect(decoder, strict)(input).pipe(
    Effect.flatMap(Schema.decodeUnknownEffect(Schema.Json)),
    Effect.mapError(e => RatcamRejected.because(name, "invalid_params", e.message)),
  );
}

const client = (request: Request) => ({
  call: <I extends InputSchema, O extends PlainSchema>(contract: { name: string; input: I; output: O }, params: NoInfer<I["Type"]>): Effect.Effect<O["Type"], RatcamFailure> =>
    Effect.gen(function* () {
      const input = yield* decodeInput(contract.name, contract.input, params);
      const result = yield* request(contract.name, input);
      return yield* Schema.decodeUnknownEffect(contract.output)(result).pipe(Effect.mapError(e => BadReply.from(contract.name, e.message)));
    }),
});
export class Ratcam extends Context.Service<Ratcam, ReturnType<typeof client>>()("@rat-stack/ratcam/client/Ratcam") {}
export const socketLayer = (options: RpcOptions) => Layer.succeed(Ratcam, client((method, params) => callRpc(options, method, params)));
export const programLayer = (binary = process.env.RATCAM_BIN ?? "ratcam", timeoutMs = 10_000) => Layer.succeed(Ratcam, client(headless(binary, timeoutMs)));
export const autoLayer = (options: RpcOptions, binary = process.env.RATCAM_BIN ?? "ratcam") => {
  const run = headless(binary, options.timeoutMs);
  // Only a failed open proves that no request was sent. Never replay a write.
  return Layer.succeed(Ratcam, client((method, params) => callRpc(options, method, params).pipe(
    Effect.catchTag("RatcamUnreachable", error => error.absent ? Effect.andThen(Effect.sync(() => console.error('headless: no feed is running')), run(method, params)) : Effect.fail(error)),
  )));
};
