// What the person sent: text, file references, editor selections, images and diagnostics.
// An image whose data the server left out is fetched in full (`session/item`) when it comes
// into view. Image bytes are shown through an object URL the page makes itself, and only
// for raster image types; nothing from the item becomes a URL directly.

import type {
  ContentBlock,
  ImageBlock,
  Item,
  ItemId,
  LineRange,
  UnknownVariant,
} from "@agentcode/protocol";
import { isKnownContentBlock } from "@agentcode/protocol";
import { useEffect, useRef, useState } from "react";
import { CodeBlock, Icon } from "../../common";
import { CopyButton, formatBytes } from "./parts";
import { useFullItem } from "./state";

type UserMessageItem = Extract<Item, { kind: "user_message" }>;
type Block = ContentBlock | UnknownVariant<"type">;

export function UserMessage({ item }: { readonly item: UserMessageItem }) {
  const blocks = item.content as readonly Block[];
  const text = blocks
    .filter((b): b is Extract<ContentBlock, { type: "text" }> => b.type === "text")
    .map((b) => b.text)
    .join("\n\n");
  return (
    <div
      className="group relative ml-auto flex max-w-[85%] flex-col gap-2 rounded-lg bg-raised px-3 py-2 text-sm"
      data-user-message=""
    >
      {blocks.map((b, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: content blocks have no ids and never move.
        <UserBlock key={i} block={b} itemId={item.id} index={i} />
      ))}
      {text !== "" ? (
        <CopyButton
          text={text}
          label="Copy prompt"
          className="absolute -top-2 -left-8 opacity-0 group-hover:opacity-100 focus:opacity-100"
        />
      ) : null}
    </div>
  );
}

function rangeText(range: LineRange | undefined | null): string {
  if (range === undefined || range === null) return "";
  return range.start_line === range.end_line
    ? `:${range.start_line}`
    : `:${range.start_line}-${range.end_line}`;
}

function UserBlock({
  block,
  itemId,
  index,
}: {
  readonly block: Block;
  readonly itemId: ItemId;
  readonly index: number;
}) {
  if (!isKnownContentBlock(block)) {
    return (
      <p className="text-xs text-muted" data-unknown-content="">
        Unsupported attachment: {String(block.type)}
      </p>
    );
  }
  switch (block.type) {
    case "text":
      return <p className="break-words whitespace-pre-wrap">{block.text}</p>;
    case "file":
      return (
        <p className="flex items-center gap-1.5 font-mono text-xs" data-attachment="file">
          <Icon name="read" size={14} className="shrink-0 text-muted" />
          <span className="min-w-0 break-all">
            {block.path}
            {rangeText(block.range)}
          </span>
        </p>
      );
    case "selection":
      return (
        <div data-attachment="selection">
          <p className="mb-1 font-mono text-xs text-muted">
            {block.path}
            {rangeText(block.range)}
          </p>
          <CodeBlock code={block.text} />
        </div>
      );
    case "image":
      return <ImageAttachment block={block} itemId={itemId} index={index} />;
    case "diagnostics":
      return (
        <div className="text-xs" data-attachment="diagnostics">
          <p className="font-mono text-muted">Diagnostics: {block.path}</p>
          <ul className="mt-1 flex flex-col gap-0.5 font-mono">
            {block.entries.map((d, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: diagnostics have no ids.
              <li key={i} data-severity={d.severity}>
                {d.line}: {d.severity}: {d.message}
                {d.source !== undefined ? ` (${d.source})` : ""}
              </li>
            ))}
          </ul>
        </div>
      );
    default:
      return null;
  }
}

/** Raster types an `<img>` may show from bytes. SVG (which can carry script) is left out. */
const SHOWN_TYPES = new Set(["image/png", "image/jpeg", "image/gif", "image/webp", "image/avif"]);

function ImageAttachment({
  block,
  itemId,
  index,
}: {
  readonly block: ImageBlock;
  readonly itemId: ItemId;
  readonly index: number;
}) {
  const [full, fetchFull] = useFullItem(itemId);
  const ref = useRef<HTMLDivElement>(null);
  const data = block.data ?? fullImageData(full?.state === "loaded" ? full.item : undefined, index);
  const missing = data === undefined;
  const state = full?.state;

  // Fetch the full item once the image comes into view (or at once without an observer:
  // the row is mounted only near the viewport anyway).
  useEffect(() => {
    if (!missing || state !== undefined) return;
    const el = ref.current;
    if (el === null || typeof IntersectionObserver === "undefined") {
      fetchFull();
      return;
    }
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) {
        observer.disconnect();
        fetchFull();
      }
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [missing, state, fetchFull]);

  const url = useObjectUrl(data, block.media_type);
  const size = typeof block.size === "number" ? formatBytes(block.size) : "";
  const label = `Image (${block.media_type}${size !== "" ? `, ${size}` : ""})`;
  return (
    <div ref={ref} data-attachment="image" data-image-state={url !== null ? "shown" : state}>
      {url !== null ? (
        <img src={url} alt={label} className="max-h-80 max-w-full rounded border border-line" />
      ) : (
        <p className="flex items-center gap-2 text-xs text-muted">
          <span>{label}</span>
          {missing && state === "loading" ? <span>Loading…</span> : null}
          {missing && state === "failed" ? (
            <button type="button" className="underline hover:text-fg" onClick={fetchFull}>
              Could not load it. Try again
            </button>
          ) : null}
        </p>
      )}
    </div>
  );
}

function fullImageData(item: Item | undefined, index: number): string | undefined {
  if (item === undefined || item.kind !== "user_message") return undefined;
  const b = item.content[index];
  return b !== undefined && b.type === "image" ? b.data : undefined;
}

/** An object URL for base64 image bytes, revoked when no longer used. */
function useObjectUrl(data: string | undefined, mediaType: string): string | null {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    if (data === undefined || !SHOWN_TYPES.has(mediaType)) return;
    if (typeof URL.createObjectURL !== "function") return;
    let bytes: Uint8Array<ArrayBuffer>;
    try {
      const raw = atob(data);
      bytes = new Uint8Array(raw.length);
      for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
    } catch {
      return;
    }
    const made = URL.createObjectURL(new Blob([bytes], { type: mediaType }));
    setUrl(made);
    return () => {
      URL.revokeObjectURL(made);
      setUrl(null);
    };
  }, [data, mediaType]);
  return url;
}
