import { readFile } from "node:fs/promises";
import { createServer, get } from "node:http";
import { Console, Effect, Schema } from "effect";
import type { RatcamSettings } from "./config.js";
import { makeSocketDriver } from "./driver.js";
import { line, planTiming, Timing, Words, type TimingPlan, type Word } from "./timing.js";
import { timingPage } from "./timing-page.js";

interface Player {
  readonly feed: string;
  readonly words: readonly Word[];
  readonly play: (settings: Timing) => Promise<TimingPlan>;
  readonly rest: () => Promise<void>;
}

const readJson = <A>(path: string, decode: (source: string) => A) => Effect.tryPromise({
  try: async () => decode(await readFile(path, "utf8")),
  catch: cause => new Error(`Cannot load ${path}: ${String(cause)}`),
});

const parse = Schema.decodeUnknownSync(Schema.fromJsonString(Timing), { onExcessProperty: "error" });

export async function serveTiming({ feed, words, play, rest }: Player) {
  if (!/^http:\/\/127\.0\.0\.1:\d+\/$/u.test(feed)) throw new Error("Expected a local ratcam live feed");
  const page = timingPage(words);
  let pending = Promise.resolve();
  let endsAt = 0;
  const server = createServer((req, res) => {
    const address = server.address();
    if (!address || typeof address === "string") return res.writeHead(503).end();
    const host = `127.0.0.1:${address.port}`;
    const origin = req.headers.origin;
    if (req.headers.host !== host || ((origin !== undefined || req.method !== "GET") && origin !== `http://${host}`)) {
      return res.writeHead(403).end("Open the printed timing address directly.");
    }
    res.setHeader("Cache-Control", "no-store");
    res.setHeader("Content-Security-Policy", "default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'");
    res.setHeader("Cross-Origin-Resource-Policy", "same-origin");
    if (req.method === "GET" && req.url === "/") return res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" }).end(page);
    if (req.method === "GET" && req.url === "/stream") {
      const stream = get(feed + "stream.mjpg", source => {
        res.writeHead(200, { "Content-Type": source.headers["content-type"] ?? "image/jpeg" });
        source.on("error", () => res.destroy()).pipe(res);
      });
      stream.on("error", () => res.destroy());
      res.on("close", () => stream.destroy());
      return;
    }
    const path = req.url;
    if (req.method !== "POST" || !(path === "/play" || path === "/rest" || path === "/plan")) return res.writeHead(404).end();
    let body = "";
    req.setEncoding("utf8");
    req.on("data", (chunk: string) => { if (body.length <= 4096) body += chunk; });
    req.on("end", () => {
      // A tab closing during a replay must put its rest cue after that replay.
      pending = pending.then(async () => {
        if (path === "/rest") {
          await rest();
          endsAt = 0;
          res.writeHead(204).end();
          return;
        }
        if (body.length > 4096) return void res.writeHead(413).end();
        let settings: Timing;
        try { settings = parse(body); }
        catch { return void res.writeHead(400).end("Expected rat-timing-1 settings"); }
        const plan = path === "/play" ? await play(settings) : planTiming(settings, words);
        if (path === "/play") endsAt = performance.now() + plan.duration * 1000;
        res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify(plan));
      }).catch(() => { res.writeHead(502).end("Cannot reach the live rat. Restart ratcam live and the timing page."); });
    });
  });
  await new Promise<void>((resolve, reject) => server.once("error", reject).listen(0, "127.0.0.1", resolve));
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("No timing port");
  async function close() {
    server.close();
    server.closeAllConnections();
    // A play already sent to the feed must finish queuing before its rest.
    await pending;
    if (performance.now() < endsAt) await rest();
  }
  return { server, url: `http://127.0.0.1:${address.port}`, close };
}

export const timingCommand = Effect.fn("Ratcam.timingCommand")(function* timingCommand(config: RatcamSettings, args: string[]) {
  const usage = "Usage: pnpm ratcam timing [settings.json | --words] [words.json]";
  const [file, wordFile] = args;
  if (file === "--help" && !wordFile) return yield* Console.log(usage);
  if (args.length > 2 || wordFile?.startsWith("-") ||
      (file === "--words" ? !wordFile : file?.startsWith("-"))) {
    return yield* Effect.fail(new Error(usage));
  }
  if (config.grant === "observe") return yield* Effect.fail(new Error("Timing needs RATCAM_GRANT=perform"));
  const driver = makeSocketDriver(config);
  const { timing, timingRest, feedUrl } = driver;
  if (!timing || !feedUrl || !timingRest) return yield* Effect.fail(new Error("Use the public socket driver"));
  const words = wordFile ? yield* readJson(wordFile, Schema.decodeUnknownSync(Schema.fromJsonString(Words), {
    onExcessProperty: "error",
  })) : line;
  const play = (settings: Timing) => timing({ settings, words });
  if (file && file !== "--words") {
    const settings = yield* readJson(file, parse);
    return yield* Console.log(JSON.stringify(yield* play(settings)));
  }
  const feed = yield* feedUrl;
  if (!feed) return yield* Effect.fail(new Error("Start ratcam live before opening the timing page"));
  const { close, url } = yield* Effect.tryPromise({
    try: () => serveTiming({
      feed, words, play: settings => Effect.runPromise(play(settings)), rest: () => Effect.runPromise(timingRest),
    }),
    catch: cause => new Error(`Cannot open the timing page: ${String(cause)}`),
  });
  yield* Console.log(url);
  // NodeRuntime already interrupts the command on SIGINT and SIGTERM.
  const waitForHangup = Effect.callback<void>(resume => {
    const hangup = () => resume(Effect.interrupt);
    // The shell and terminal can both hang up. Keep listening through the rest.
    process.on("SIGHUP", hangup);
  });
  // Bound both the in-flight play and its rest if the feed disappears.
  const shutdown = Effect.tryPromise(close).pipe(Effect.interruptible, Effect.timeoutOption(750), Effect.ignore);
  return yield* waitForHangup.pipe(Effect.ensuring(shutdown));
});
