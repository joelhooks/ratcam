import { NodeSocket } from "@effect/platform-node";
import { Effect, Option, Schema } from "effect";
import { Socket } from "effect/socket";

import {
  BadReply,
  RatcamRejected,
  RatcamTimeout,
  RatcamUnreachable,
  SocketClosed,
} from "./errors.js";

export const Endpoint = Schema.TaggedUnion({
  Unix: { path: Schema.String.check(Schema.isNonEmpty()) },
});

export type Endpoint = typeof Endpoint.Type;

export const nameOf = Endpoint.match({
  Unix: ({ path }) => path,
});

const connect = Endpoint.match({
  Unix: ({ path }) => NodeSocket.makeNet({ path }),
});

const CommandError = Schema.Struct({
  code: Schema.String,
  message: Schema.String,
  hint: Schema.optionalKey(Schema.NullOr(Schema.String)),
});

const Reply = Schema.fromJsonString(
  Schema.Struct({
    jsonrpc: Schema.Literal("2.0"),
    id: Schema.NullOr(Schema.Union([Schema.Int, Schema.String])),
    result: Schema.optionalKey(Schema.Json),
    error: Schema.optionalKey(
      Schema.Struct({
        code: Schema.Finite,
        message: Schema.String,
        data: Schema.optionalKey(Schema.Json),
      })
    ),
  })
);

const decodeReply = Schema.decodeUnknownEffect(Reply);

const decodeCommandError = Schema.decodeUnknownOption(CommandError);

const codeNames = new Map([
  [-32_700, "parse_error"],
  [-32_601, "unknown_command"],
  [-32_602, "invalid_params"],
  [-32_001, "timeout"],
]);

const requestId = 1;

const readLine = Effect.fnUntraced(function* readLine(
  method: string,
  pull: Effect.Effect<readonly string[], Socket.SocketError>
) {
  let buffered = "";

  while (!buffered.includes("\n")) {
    const chunks = yield* pull.pipe(
      Effect.mapError(() =>
        new SocketClosed({ method, message: "Socket closed before a full reply. Check state before repeating a change." })
      )
    );

    buffered += chunks.join("");
  }

  return buffered.slice(0, buffered.indexOf("\n"));
});

export interface RpcOptions {
  readonly endpoint: Endpoint;
  readonly timeoutMs: number;
}

const exchange = Effect.fnUntraced(function* exchange(
  endpoint: Endpoint,
  method: string,
  params: Schema.Json
) {
  const unreachable = (error: Socket.SocketError) => {
    const { reason } = error;
    const absent = reason._tag === "SocketOpenError" && Schema.is(
      Schema.Struct({ code: Schema.Literals(["ENOENT", "ECONNREFUSED"]) })
    )(reason.cause);
    return RatcamUnreachable.at(nameOf(endpoint), method, absent);
  };
  const socket = yield* connect(endpoint).pipe(Effect.mapError(unreachable));

  const pull = yield* Socket.readerString(socket).pipe(
    Effect.mapError(unreachable)
  );

  const writer = yield* socket.writer;

  yield* writer
    .write(
      `${JSON.stringify({ jsonrpc: "2.0", id: requestId, method, params })}\n`
    )
    .pipe(Effect.mapError(() => new SocketClosed({
      method, message: "Socket closed while sending. Check state before repeating a change.",
    })));

  return yield* readLine(method, pull);
}, Effect.scoped);

export const callRpc = Effect.fn("Ratcam.rpc")(function* callRpc(
  { endpoint, timeoutMs }: RpcOptions,
  method: string,
  params: Schema.Json
) {
  yield* Effect.annotateCurrentSpan({ "ratcam.method": method });

  const line = yield* exchange(endpoint, method, params).pipe(
    Effect.timeoutOrElse({
      duration: timeoutMs,
      orElse: () => Effect.fail(RatcamTimeout.after(method, timeoutMs)),
    })
  );

  const reply = yield* decodeReply(line).pipe(
    Effect.mapError(() => BadReply.from(method, "it isn't JSON-RPC 2.0"))
  );

  if (reply.id !== requestId) {
    return yield* BadReply.from(method, "it answers a different request");
  }

  if (reply.error !== undefined) {
    if (reply.error.code === -32_001) return yield* RatcamTimeout.after(method, timeoutMs);
    const { code, message, data } = reply.error;

    const detail = Option.getOrElse(decodeCommandError(data), () => ({
      code: codeNames.get(code) ?? "failed",
      message,
      hint: null,
    }));

    return yield* RatcamRejected.because(
      method,
      detail.code,
      detail.message,
      detail.hint ?? undefined
    );
  }

  if (reply.result === undefined) {
    return yield* BadReply.from(method, "it has no result and no error");
  }

  return reply.result;
});
