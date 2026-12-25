/* oxlint-disable eslint/max-classes-per-file -- These failures form one closed error union for the driver boundary. */
import { Schema } from "effect";

export class RatcamUnreachable extends Schema.TaggedError<
  RatcamUnreachable,
  { readonly brand: unique symbol }
>()("RatcamUnreachable", {
  absent: Schema.optionalKey(Schema.Boolean),
  method: Schema.String,
  message: Schema.String,
}) {
  static at(endpoint: string, method: string, absent = false) {
    return new RatcamUnreachable({
      absent,
      method,
      message: `Ratcam isn't answering at ${endpoint}. No camera or editor serves that socket. Fix: start \`ratcam live\`, or set \`RATCAM_SOCKET\` or \`RATCAM_ENDPOINT\`.`,
    });
  }
}

export class RatcamTimeout extends Schema.TaggedError<
  RatcamTimeout,
  { readonly brand: unique symbol }
>()("RatcamTimeout", { method: Schema.String, message: Schema.String }) {
  static after(method: string, millis: number) {
    return new RatcamTimeout({
      method,
      message: `Ratcam didn't answer ${method} in ${millis} ms. The change may still have landed. Fix: check \`rig.inspect\` for clothes or \`puppet.state()\` for holds before you send it again.`,
    });
  }
}

export class SocketClosed extends Schema.TaggedError<SocketClosed>()("SocketClosed", {
  method: Schema.String,
  message: Schema.String,
}) {}

export class BadReply extends Schema.TaggedError<
  BadReply,
  { readonly brand: unique symbol }
>()("BadReply", { method: Schema.String, message: Schema.String }) {
  static from(method: string, detail: string) {
    return new BadReply({
      method,
      message: `Ratcam's reply to ${method} isn't usable: ${detail}. The two sides disagree about the protocol. Fix: compare \`ratcam commands describe ${method}\` with this cartridge's schema.`,
    });
  }
}

export class RatcamRejected extends Schema.TaggedError<
  RatcamRejected,
  { readonly brand: unique symbol }
>()("RatcamRejected", {
  method: Schema.String,
  code: Schema.String,
  message: Schema.String,
  hint: Schema.optionalKey(Schema.String),
}) {
  static because(method: string, code: string, reason: string, hint?: string) {
    return new RatcamRejected({
      method,
      code,
      message:
        hint === undefined
          ? reason
          : `${reason.replace(/[.\s]+$/u, "")}. Fix: ${hint}`,
      ...(hint === undefined ? {} : { hint }),
    });
  }
}

export class RevisionConflict extends Schema.TaggedError<
  RevisionConflict,
  { readonly brand: unique symbol }
>()("RevisionConflict", {
  expected: Schema.Natural,
  actual: Schema.NullOr(Schema.Natural),
  message: Schema.String,
}) {
  static between(expected: number, actual: number | null) {
    return new RevisionConflict({
      expected,
      actual,
      message: `The puppet moved on. You expected revision ${expected} and it's at ${actual ?? "an unknown one"}, so nothing changed. Fix: read \`puppet.state()\` and decide again.`,
    });
  }
}

export class LipsyncGuarded extends Schema.TaggedError<
  LipsyncGuarded,
  { readonly brand: unique symbol }
>()("LipsyncGuarded", {
  paths: Schema.Array(Schema.String),
  message: Schema.String,
}) {
  static on(paths: readonly string[]) {
    return new LipsyncGuarded({
      paths,
      message: `He is talking, and his voice has the mouth. Changing ${paths.join(", ")} now would break lip-sync, so nothing changed. Fix: wait until \`state.voice\` is false, use a smirk or the muzzle instead, or pass \`overrideLipsync: true\`.`,
    });
  }
}

export class OnAirGuarded extends Schema.TaggedError<
  OnAirGuarded,
  { readonly brand: unique symbol }
>()("OnAirGuarded", {
  actions: Schema.Array(Schema.String),
  message: Schema.String,
}) {
  static on(actions: readonly string[]) {
    return new OnAirGuarded({
      actions,
      message: `The camera is on air, and ${actions.join(", ")} belongs to the programme. Viewers would see it change mid-call, so nothing changed. Fix: do it off air, or pass \`allowProgramChange: true\` if the producer asked for it.`,
    });
  }
}

export class NotClearedForAir extends Schema.TaggedError<
  NotClearedForAir,
  { readonly brand: unique symbol }
>()("NotClearedForAir", {
  controls: Schema.Array(Schema.String),
  message: Schema.String,
}) {
  static on(controls: readonly string[]) {
    return new NotClearedForAir({
      controls,
      message: `${controls.join(", ")} isn't cleared for air. Check puppet.schema for other controls or try it off air.`,
    });
  }
}

export class PanicHold extends Schema.TaggedError<
  PanicHold,
  { readonly brand: unique symbol }
>()("PanicHold", { message: Schema.String }) {
  static for(detail: string) {
    return new PanicHold({
      message: `Someone just pressed panic reset. ${detail}. Fix: wait, then read \`puppet.state()\` before moving him again.`,
    });
  }
}

export class UnsupportedByServer extends Schema.TaggedError<
  UnsupportedByServer,
  { readonly brand: unique symbol }
>()("UnsupportedByServer", {
  features: Schema.Array(Schema.String),
  message: Schema.String,
}) {
  static of(features: readonly string[]) {
    return new UnsupportedByServer({
      features,
      message: `This ratcam can't do ${features.join(", ")}. Its version has no command for it, so nothing changed. Fix: update ratcam, or use a control that \`puppet.schema()\` marks as supported.`,
    });
  }
}

export class InvalidPose extends Schema.TaggedError<
  InvalidPose,
  { readonly brand: unique symbol }
>()("InvalidPose", {
  paths: Schema.Array(Schema.String),
  message: Schema.String,
}) {
  static because(paths: readonly string[], message: string) {
    return new InvalidPose({ paths, message });
  }
}

export const RatcamFailure = Schema.Union([
  RatcamUnreachable,
  RatcamTimeout,
  SocketClosed,
  BadReply,
  RatcamRejected,
  RevisionConflict,
  LipsyncGuarded,
  OnAirGuarded,
  NotClearedForAir,
  PanicHold,
  UnsupportedByServer,
  InvalidPose,
]);

export type RatcamFailure = typeof RatcamFailure.Type;
