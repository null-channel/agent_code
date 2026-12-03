// Line channels: the stdio driver protocol carries one JSON-RPC message per line, `\n`
// terminated, no embedded newlines (crates/ac-protocol/src/framing.rs). A channel yields incoming
// lines and sends outgoing ones; the dispatcher does the JSON.

import { createInterface } from "node:readline";
import type { Readable, Writable } from "node:stream";

/** A bidirectional line channel. */
export interface LineChannel {
  /** Incoming lines without their terminator. Ends when the peer closes its side. */
  readonly lines: AsyncIterable<string>;
  /** Sends one line; the channel adds the terminator. */
  send(line: string): void;
  /** Waits until everything sent so far has been handed to the peer. */
  flush(): Promise<void>;
}

/** A channel over a readable and a writable stream (stdin and stdout for a real driver). */
export function streamChannel(input: Readable, output: Writable): LineChannel {
  const rl = createInterface({ input, crlfDelay: Number.POSITIVE_INFINITY, terminal: false });
  return {
    lines: rl,
    send(line: string): void {
      output.write(`${line}\n`);
    },
    flush(): Promise<void> {
      return new Promise((resolve) => {
        if (output.writableLength === 0) resolve();
        else output.once("drain", () => resolve());
      });
    },
  };
}

/** An unbounded async queue of lines, closed once. Used by the in-memory channel pair. */
export class LineQueue implements AsyncIterable<string> {
  private readonly buffer: string[] = [];
  private waiter: ((r: IteratorResult<string>) => void) | undefined;
  private closed = false;

  /** Adds a line. Ignored after `close`. */
  push(line: string): void {
    if (this.closed) return;
    const waiter = this.waiter;
    if (waiter !== undefined) {
      this.waiter = undefined;
      waiter({ value: line, done: false });
    } else {
      this.buffer.push(line);
    }
  }

  /** Ends the queue once the buffered lines have been read. */
  close(): void {
    this.closed = true;
    const waiter = this.waiter;
    if (waiter !== undefined && this.buffer.length === 0) {
      this.waiter = undefined;
      waiter({ value: undefined, done: true });
    }
  }

  [Symbol.asyncIterator](): AsyncIterator<string> {
    return {
      next: (): Promise<IteratorResult<string>> => {
        const line = this.buffer.shift();
        if (line !== undefined) return Promise.resolve({ value: line, done: false });
        if (this.closed) return Promise.resolve({ value: undefined, done: true });
        return new Promise((resolve) => {
          this.waiter = resolve;
        });
      },
      return: (): Promise<IteratorResult<string>> => {
        this.close();
        return Promise.resolve({ value: undefined, done: true });
      },
    };
  }
}

/** Two connected in-memory channels: what one side sends, the other receives. */
export function channelPair(): { host: MemoryChannel; driver: MemoryChannel } {
  const toDriver = new LineQueue();
  const toHost = new LineQueue();
  return {
    host: new MemoryChannel(toHost, toDriver),
    driver: new MemoryChannel(toDriver, toHost),
  };
}

/** One end of an in-memory channel pair. */
export class MemoryChannel implements LineChannel {
  readonly lines: AsyncIterable<string>;
  private readonly outgoing: LineQueue;

  constructor(incoming: LineQueue, outgoing: LineQueue) {
    this.lines = incoming;
    this.outgoing = outgoing;
  }

  send(line: string): void {
    if (line.includes("\n")) throw new Error("a framed line must not contain a newline");
    this.outgoing.push(line);
  }

  flush(): Promise<void> {
    return Promise.resolve();
  }

  /** Closes this side's outgoing direction (the peer's `lines` end). */
  end(): void {
    this.outgoing.close();
  }
}
