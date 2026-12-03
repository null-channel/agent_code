// Running a driver as a process: serve it on stdin and stdout, log to stderr, exit when done.

import { streamChannel } from "./channel.js";
import { serveDriver } from "./server.js";
import type { Driver, Logger } from "./types.js";

/**
 * Serves `driver` on stdin/stdout until `driver/shutdown` or end of input, then exits with
 * status 0. stdout carries only protocol lines, so a driver must log through `log` (stderr),
 * never `console.log`.
 */
export async function runStdioDriver(driver: Driver, log?: Logger): Promise<never> {
  const channel = streamChannel(process.stdin, process.stdout);
  const options = log === undefined ? {} : { log };
  try {
    await serveDriver(driver, channel, options);
  } catch (err) {
    process.stderr.write(
      `driver loop failed: ${err instanceof Error ? err.message : String(err)}\n`,
    );
    process.exit(1);
  }
  process.exit(0);
}
