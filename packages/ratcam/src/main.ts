#!/usr/bin/env node
import { NodeRuntime, NodeServices } from "@effect/platform-node";
import { toCommand } from "@rat-stack/capability";
import { Console, Effect, Layer } from "effect";
import { Command } from "effect/cli";
import { timingCommand } from "./timing-server.js";
import { autoLayer } from "./client.js";
import { layerCodeModeSandbox, ratcamExecute } from "./codemode.js";
import { layerFrom, loadSettings } from "./config.js";
import { commands } from "./generated.js";
import { layerGrant } from "./safety.js";
import { layerDirectMcp, layerMcp } from "./server.js";

const [mode, code] = process.argv.slice(2);
const cli = Effect.gen(function* () {
  const settings = yield* loadSettings();
  if (mode === "execute") {
    if (!code) return yield* Effect.fail(new Error("Pass a JavaScript function body after execute"));
    const result = yield* ratcamExecute.capability.handler({ code }).pipe(
      Effect.provide(layerFrom(settings)),
      Effect.provide(layerGrant(settings.grant)),
      Effect.provide(layerCodeModeSandbox),
    );
    return yield* Console.log(JSON.stringify(result));
  }
  if (settings.simulate) return yield* Effect.fail(new Error("Use execute or MCP for simulation. Raw commands require a real ratcam."));
  if (mode === "timing") return yield* timingCommand(settings, process.argv.slice(3));
  const root = Command.make("ratcam").pipe(Command.withSubcommands(
    Object.values(commands).map(capability => toCommand(capability)),
  ));
  return yield* Command.run(root, { version: "0.1.0" }).pipe(Effect.provide(autoLayer(settings)));
});

if (mode === "mcp" || mode === "code-mode") {
  NodeRuntime.runMain(Layer.launch(mode === "mcp" ? layerDirectMcp : layerMcp));
} else {
  NodeRuntime.runMain(cli.pipe(
    Effect.provide(NodeServices.layer),
    Effect.tapError(error => Console.error(error instanceof Error ? error.message : String(error))),
  ), { disableErrorReporting: true });
}
