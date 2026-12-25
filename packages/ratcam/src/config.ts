import { Config, Effect, Layer, Option, Schema } from "effect";

import { layerSocket } from "./driver.js";
import { makeFakeRat } from "./fake.js";
import { Endpoint } from "./rpc.js";
import { AirMode, CurrentAirMode, Grant } from "./safety.js";

export class InvalidEndpoint extends Schema.TaggedError<
  InvalidEndpoint,
  { readonly brand: unique symbol }
>()("InvalidEndpoint", { message: Schema.String }) {}

export const parseEndpoint = Effect.fn("Ratcam.parseEndpoint")(function* parseEndpoint(text: string) {
  if (text.startsWith("/")) return Endpoint.cases.Unix.make({ path: text });
  if (URL.canParse(text)) {
    const url = new URL(text);
    if (url.protocol === "unix:" && !url.host && url.pathname.length > 1) {
      return Endpoint.cases.Unix.make({ path: url.pathname });
    }
  }
  return yield* new InvalidEndpoint({ message: "Only local sockets are supported. Set RATCAM_SOCKET to a Unix socket path." });
});

const optional = (name: string) =>
  Config.option(Config.NonEmptyString(name)).pipe(
    Config.map(Option.getOrUndefined)
  );

const settings = Config.all({
  endpoint: optional("RATCAM_ENDPOINT"),
  socket: optional("RATCAM_SOCKET"),
  runtimeDir: optional("XDG_RUNTIME_DIR"),
  tmpDir: optional("TMPDIR"),
  user: optional("USER"),
  snapshotDir: optional("RATCAM_SNAPSHOT_DIR"),
  timeoutMs: Config.Int("RATCAM_TIMEOUT_MS").pipe(Config.withDefault(10_000)),
  simulate: Config.Boolean("RATCAM_SIMULATE").pipe(Config.withDefault(false)),
  grant: Config.schema(Grant, "RATCAM_GRANT").pipe(
    Config.withDefault("perform")
  ),
  mode: Config.schema(AirMode, "RATCAM_MODE").pipe(Config.withDefault("live")),
});

export interface SocketPlace {
  readonly socket?: string | undefined;
  readonly runtimeDir?: string | undefined;
  readonly tmpDir?: string | undefined;
  readonly user?: string | undefined;
}

export const socketPathOf = (
  { socket, runtimeDir, tmpDir, user }: SocketPlace,
  platform: string
) => {
  if (socket !== undefined) {
    return socket;
  }

  if (runtimeDir !== undefined) {
    return `${runtimeDir}/ratcam/td.sock`;
  }

  return platform === "darwin" && tmpDir !== undefined
    ? `${tmpDir.replace(/\/$/u, "")}/ratcam/td.sock`
    : `/tmp/ratcam-${user ?? "user"}/td.sock`;
};

export const loadSettings = Effect.fn("Ratcam.loadSettings")(
  function* loadSettings() {
    const found = yield* settings;

    const endpoint =
      found.endpoint === undefined
        ? Endpoint.cases.Unix.make({
            path: socketPathOf(found, process.platform),
          })
        : yield* parseEndpoint(found.endpoint);

    const isLocalDefault =
      found.endpoint === undefined && found.socket === undefined;

    const snapshotDir =
      found.snapshotDir ??
      (isLocalDefault && found.tmpDir !== undefined
        ? `${found.tmpDir}/ratcam-snapshots`
        : undefined);

    return {
      endpoint,
      timeoutMs: found.timeoutMs,
      simulate: found.simulate,
      grant: found.grant,
      mode: found.mode,
      ...(snapshotDir === undefined ? {} : { snapshotDir }),
    };
  }
);

export type RatcamSettings = Effect.Success<ReturnType<typeof loadSettings>>;

export const layerFrom = ({
  simulate,
  mode,
  grant: _grant,
  ...options
}: RatcamSettings) =>
  Layer.merge(
    simulate ? Layer.suspend(() => makeFakeRat().layer) : layerSocket(options),
    Layer.succeed(CurrentAirMode, mode)
  );
