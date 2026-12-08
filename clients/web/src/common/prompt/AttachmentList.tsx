// What goes with the prompt besides its text: image previews and file references, each
// removable before sending.

import { IconButton } from "../components/Button";
import { previewUrl } from "./attachments";
import { formatBytes, mentionsPath } from "./blocks";
import type { Draft } from "./draft";

export function AttachmentList({
  draft,
  disabled,
  onRemoveImage,
  onRemoveMention,
}: {
  readonly draft: Draft;
  readonly disabled: boolean;
  readonly onRemoveImage: (id: string) => void;
  readonly onRemoveMention?: (path: string) => void;
}) {
  const mentions = draft.mentions.filter((p) => mentionsPath(draft.text, p));
  if (draft.images.length === 0 && mentions.length === 0) return null;
  return (
    <ul className="flex flex-wrap gap-2" aria-label="Attachments">
      {draft.images.map((image) => {
        const src = previewUrl(image);
        return (
          <li
            key={image.id}
            className="flex items-center gap-2 rounded-md border border-line bg-raised p-1 pr-0.5 text-xs"
            data-attachment="image"
          >
            {src !== null ? (
              <img src={src} alt="" className="h-10 w-10 rounded object-cover" />
            ) : null}
            <span className="max-w-40 truncate" title={image.name}>
              {image.name}
            </span>
            <span className="text-muted">{formatBytes(image.size)}</span>
            <IconButton
              icon="close"
              size="sm"
              label={`Remove ${image.name}`}
              disabled={disabled}
              onClick={() => onRemoveImage(image.id)}
            />
          </li>
        );
      })}
      {mentions.map((path) => (
        <li
          key={path}
          className="flex items-center gap-1 rounded-md border border-line bg-raised py-0.5 pl-2 pr-0.5 text-xs"
          data-attachment="file"
          title="Sent as a file reference: the agent reads the file itself"
        >
          <span className="font-mono">{path}</span>
          <IconButton
            icon="close"
            size="sm"
            label={`Remove ${path}`}
            disabled={disabled}
            onClick={() => onRemoveMention?.(path)}
          />
        </li>
      ))}
    </ul>
  );
}
