import { NodeServices } from "@effect/platform-node";
import { toToolkit } from "@rat-stack/capability/toolkit";
import { Effect, Layer, Logger, Schema } from "effect";
import { McpProtocol, McpServer, Tool, Toolkit } from "effect/ai";
import { ratcamMounts } from "./capabilities.js";
import { layerCodeModeSandbox, ratcamCodeMode } from "./codemode.js";
import { layerFrom, loadSettings } from "./config.js";
import { layerGrant } from "./safety.js";

const protocols = [McpProtocol.v2025_06_18, McpProtocol.v2025_03_26, McpProtocol.v2024_11_05] as const;
const stdio = McpServer.layerStdio({ name: "ratcam", version: "0.1.0", protocols });
const runtime = Layer.unwrap(Effect.map(loadSettings(), settings =>
  Layer.merge(layerFrom(settings), layerGrant(settings.grant))));
const services = Layer.mergeAll(stdio, runtime, Layer.succeed(Logger.LogToStderr, true));

const direct = toToolkit(ratcamMounts.mcp.entries);
// Validate empty inputs with an Effect schema, but keep the explicit
// properties object required by some clients in the advertised schema.
const empty = Schema.Record(Schema.String, Schema.Never);
const rawInput = (tool: Tool.Any): boolean => Tool.isDynamic(tool);
const strict = Toolkit.make(...Object.values(direct.toolkit.tools).map(tool =>
  rawInput(tool)
    ? Object.assign(tool.setParameters(empty), {
        jsonSchema: { type: "object", properties: {}, additionalProperties: false },
      })
    : tool.annotate(Tool.Strict, true)));
export const layerDirectMcp = McpServer.toolkit(strict).pipe(
  Layer.provide(direct.layer), Layer.provide(services), Layer.provide(NodeServices.layer),
);
export const layerMcp = McpServer.toolkit(ratcamCodeMode.toolkit).pipe(
  Layer.provide(ratcamCodeMode.layer), Layer.provide(layerCodeModeSandbox),
  Layer.provide(services), Layer.provide(NodeServices.layer),
);
