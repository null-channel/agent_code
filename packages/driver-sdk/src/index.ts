// @agentcode/driver-sdk: write an out-of-process agentcode driver in TypeScript.
//
// Implement `Driver` (and a `DriverSessionHandler` per session), emit events through the
// `SessionEmitter` each session gets, and run it with `runStdioDriver`. Test it in memory with
// `DriverHarness`. The wire types come from @agentcode/protocol.

export { baseCapabilities } from "./capabilities.js";
export {
  channelPair,
  type LineChannel,
  LineQueue,
  MemoryChannel,
  streamChannel,
} from "./channel.js";
export {
  type CompleteTurnOptions,
  type EventSink,
  MAX_EVENT_PAYLOAD_BYTES,
  SessionEmitter,
} from "./emitter.js";
export {
  crashed,
  DriverError,
  invalidParams,
  invalidState,
  notFound,
  SequenceError,
  unsupported,
} from "./errors.js";
export { createEchoDriver } from "./example/echo.js";
export { type FittedText, fitJson, jsonBytes, omittedMarker, shortenText } from "./fit.js";
export { DriverHarness, type HarnessOptions, RpcError } from "./harness.js";
export { applyDelta, applyDriverPatch, deltaFits, isFinalStatus } from "./items.js";
export {
  hasImages,
  type LoweredImage,
  type LoweredInput,
  lowerInput,
  renderDiagnostics,
  renderFile,
  renderRange,
  renderSelection,
} from "./lower.js";
export { type ServeOptions, serveDriver } from "./server.js";
export { runStdioDriver } from "./stdio.js";
export { type SubagentTask, startSubagent } from "./subagent.js";
export type { Driver, DriverSessionHandler, Logger, OpenedSession } from "./types.js";
export { checkEventSequence } from "./validate.js";
