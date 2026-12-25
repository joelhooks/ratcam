export { planTiming, Timing, TimingPlan, Words, line, eye, robot, type Word } from "./timing.js";
export { ratcamCapabilities, ratcamMounts } from "./capabilities.js";

export {
  codeModeLimits,
  layerCodeModeSandbox,
  layerPuppetSandbox,
  puppetNotes,
  puppetRuntime,
  ratcamCodeMode,
  ratcamExecute,
  withPuppet,
} from "./codemode.js";

export {
  InvalidEndpoint,
  layerFrom,
  loadSettings,
  parseEndpoint,
  socketPathOf,
  type RatcamSettings,
} from "./config.js";

export { controlAt, controls, type ControlInfo } from "./controls.js";

export {
  RatcamDriver,
  layerSocket,
  makeSocketDriver,
  type RatcamDriverService,
  type SocketDriverOptions,
} from "./driver.js";

export {
  BadReply,
  InvalidPose,
  LipsyncGuarded,
  NotClearedForAir,
  OnAirGuarded,
  PanicHold,
  RatcamFailure,
  RatcamRejected,
  RatcamTimeout,
  SocketClosed,
  RatcamUnreachable,
  RevisionConflict,
  UnsupportedByServer,
} from "./errors.js";

export { examples } from "./examples.js";

export { ChoreographInput, PoseInput, ReleaseInput } from "./pose.js";

export { Endpoint } from "./rpc.js";

export { Readiness } from "./puppet.js";

export {
  AirMode,
  CurrentAirMode,
  Grant,
  MethodSafety,
  layerGrant,
  methodSafety,
  permits,
} from "./safety.js";

export { searchCapability, searchContract, searchPuppet } from "./search.js";

export { commands } from "./generated.js";
export { Ratcam, programLayer, socketLayer, autoLayer } from "./client.js";
export { layerMcp, layerDirectMcp } from "./server.js";
