#!/usr/bin/env node

import { NodeRuntime } from "@effect/platform-node";
import { Layer } from "effect";

import { layerMcp } from "./server.js";

NodeRuntime.runMain(Layer.launch(layerMcp));
