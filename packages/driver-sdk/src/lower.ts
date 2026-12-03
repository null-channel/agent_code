// The default lowering of user content blocks to text plus images, matching the Rust rendering
// in crates/ac-driver-api/src/lower.rs so TypeScript and Rust drivers show the agent the same
// thing:
//
// - `text` is kept as is.
// - `file` becomes a reference, never the content: `File: src/main.rs (lines 10-20)`.
// - `selection` becomes a header line and a fenced excerpt (the fence is longer than any run of
//   backticks in the text).
// - `diagnostics` become `Diagnostics for <path>:` and one `- line N, <severity>: <msg> (<src>)`
//   per entry.
// - `image` blocks are kept apart, in order; an image without data is skipped.
// - Blocks of an unknown type are skipped and their type recorded.
//
// Rendered blocks are joined with a blank line.

import type {
  ContentBlock,
  DiagnosticsBlock,
  FileBlock,
  LineRange,
  SelectionBlock,
} from "@agentcode/protocol";

/** One image from the input. */
export interface LoweredImage {
  /** The IANA media type, for example `image/png`. */
  mediaType: string;
  /** Base64 data (standard alphabet, padded). */
  data: string;
}

/** User input lowered to text plus images. */
export interface LoweredInput {
  /** Every non-image block rendered and joined with blank lines. */
  text: string;
  /** The images, in input order. */
  images: LoweredImage[];
  /** Type tags of skipped blocks (unknown types, images without data). */
  skipped: string[];
}

/** Lowers user input with the default rendering. */
export function lowerInput(blocks: readonly ContentBlock[]): LoweredInput {
  const parts: string[] = [];
  const images: LoweredImage[] = [];
  const skipped: string[] = [];
  for (const block of blocks) {
    switch (block.type) {
      case "text":
        parts.push(block.text);
        break;
      case "file":
        parts.push(renderFile(block));
        break;
      case "selection":
        parts.push(renderSelection(block));
        break;
      case "diagnostics":
        parts.push(renderDiagnostics(block));
        break;
      case "image":
        if (block.data !== undefined)
          images.push({ mediaType: block.media_type, data: block.data });
        else skipped.push("image");
        break;
      default:
        skipped.push(String((block as { type: unknown }).type));
    }
  }
  return { text: parts.join("\n\n"), images, skipped };
}

/** True when the input holds an `image` block. */
export function hasImages(blocks: readonly ContentBlock[]): boolean {
  return blocks.some((b) => b.type === "image");
}

/** `line 3` or `lines 3-9`. */
export function renderRange(range: LineRange): string {
  return range.start_line === range.end_line
    ? `line ${range.start_line}`
    : `lines ${range.start_line}-${range.end_line}`;
}

/** `File: path` or `File: path (lines 10-20)`. */
export function renderFile(block: FileBlock): string {
  return block.range === undefined
    ? `File: ${block.path}`
    : `File: ${block.path} (${renderRange(block.range)})`;
}

/** A header line and a fenced excerpt. */
export function renderSelection(block: SelectionBlock): string {
  const fence = fenceFor(block.text);
  const body = block.text.endsWith("\n") ? block.text.slice(0, -1) : block.text;
  return `Selection from ${block.path} (${renderRange(block.range)}):\n${fence}\n${body}\n${fence}`;
}

/** A short list of diagnostics. */
export function renderDiagnostics(block: DiagnosticsBlock): string {
  let out = `Diagnostics for ${block.path}:`;
  if (block.entries.length === 0) out += "\n- none";
  for (const e of block.entries) {
    out += `\n- line ${e.line}, ${e.severity}: ${e.message}`;
    if (e.source !== undefined) out += ` (${e.source})`;
  }
  return out;
}

function fenceFor(text: string): string {
  let longest = 0;
  let run = 0;
  for (const c of text) {
    if (c === "`") {
      run += 1;
      longest = Math.max(longest, run);
    } else {
      run = 0;
    }
  }
  return "`".repeat(Math.max(longest + 1, 3));
}
