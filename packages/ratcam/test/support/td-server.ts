import { NodeServices, NodeSocketServer } from "@effect/platform-node";
import { Effect, FileSystem, Ref, Schema } from "effect";
import { Socket } from "effect/socket";

export class CommandFailed extends Schema.TaggedError<
  CommandFailed,
  { readonly brand: unique symbol }
>()("CommandFailed", {
  code: Schema.String,
  message: Schema.String,
  hint: Schema.optionalKey(Schema.String),
}) {}

export type Handler = (
  method: string,
  params: Schema.Json
) => Effect.Effect<unknown, CommandFailed>;

const Request = Schema.fromJsonString(
  Schema.Struct({
    jsonrpc: Schema.Literal("2.0"),
    id: Schema.Int,
    method: Schema.String,
    params: Schema.Json,
  })
);

const decodeRequest = Schema.decodeUnknownEffect(Request);

const wireCode = (code: string) => {
  if (code === "unknown_command") {
    return -32_601;
  }

  return code === "invalid_params" ? -32_602 : -32_000;
};

const errorReply = (id: number, { code, message, hint }: CommandFailed) => ({
  jsonrpc: "2.0",
  id,
  error: {
    code: wireCode(code),
    message: `${code}: ${message}${hint === undefined ? "" : ` (hint: ${hint})`}`,
    data: { code, message, ...(hint === undefined ? {} : { hint }) },
  },
});

const pieces = (text: string, size: number) =>
  Array.from({ length: Math.ceil(text.length / size) }, (_, index) =>
    text.slice(index * size, (index + 1) * size)
  );

export interface TdServerOptions {
  readonly handler: Handler;
  readonly pieceSize?: number;
  readonly reply?: (line: string) => string;
  readonly hangUp?: boolean;
  readonly mute?: boolean;
}

export const startTdServer = Effect.fn("Test.startTdServer")(
  function* startTdServer({
    handler,
    pieceSize = 65_536,
    reply = (line) => line,
    hangUp = false,
    mute = false,
  }: TdServerOptions) {
    const files = yield* FileSystem.FileSystem;
    const folder = yield* files.makeTempDirectoryScoped({ prefix: "td-" });
    const path = `${folder}/td.sock`;
    const server = yield* NodeSocketServer.make({ path });
    const requests = yield* Ref.make<readonly string[]>([]);

    const answer = Effect.fnUntraced(function* answer(line: string) {
      const { id, method, params } = yield* decodeRequest(line);

      return yield* handler(method, params).pipe(
        Effect.map((result) => ({ jsonrpc: "2.0", id, result })),
        Effect.catch((error) => Effect.succeed(errorReply(id, error)))
      );
    });

    const serve = Effect.fnUntraced(function* serve(socket: Socket.Socket) {
      const pull = yield* Socket.readerString(socket);
      const writer = yield* socket.writer;
      let buffered = "";

      while (true) {
        buffered += (yield* pull).join("");

        while (buffered.includes("\n")) {
          const end = buffered.indexOf("\n");
          const line = buffered.slice(0, end);
          buffered = buffered.slice(end + 1);
          yield* Ref.update(requests, (all) => [...all, line]);

          const text = reply(`${JSON.stringify(yield* answer(line))}\n`);

          if (hangUp) {
            yield* writer.write(text.slice(0, 10));
            yield* writer.write(new Socket.CloseEvent());
          } else if (!mute) {
            yield* Effect.forEach(pieces(text, pieceSize), (piece) =>
              Effect.andThen(writer.write(piece), Effect.yieldNow)
            );
          }
        }
      }
    }, Effect.scoped);

    yield* server
      .run((socket) => Effect.ignore(serve(socket)))
      .pipe(Effect.forkScoped);

    return { path, requests: Ref.get(requests) };
  },
  Effect.provide(NodeServices.layer)
);
