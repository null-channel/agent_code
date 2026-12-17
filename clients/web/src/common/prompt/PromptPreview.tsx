import { previewUrl } from "./attachments";
import type { Draft } from "./draft";

export function Progress({ children }: { children: string }) {
  return (
    <span role="status" className="inline-flex items-center gap-2 text-xs text-muted">
      <span
        aria-hidden="true"
        className="size-2 rounded-full bg-accent motion-safe:animate-pulse"
      />
      {children}
    </span>
  );
}

export function PromptPreview({ draft, label }: { draft: Draft; label: string }) {
  const text = draft.text.trim();
  return (
    <div className="flex flex-col items-end gap-1 py-1.5">
      {(text || draft.images.length > 0) && (
        <div className="flex w-[85%] flex-col gap-2 rounded-lg bg-raised px-3 py-2 text-sm">
          {text && <p className="break-words whitespace-pre-wrap">{text}</p>}
          {draft.images.map((image) => {
            const src = previewUrl(image);
            return src ? (
              <img
                key={image.id}
                src={src}
                alt={image.name}
                className="max-h-40 max-w-full self-start rounded object-contain"
              />
            ) : (
              <span key={image.id}>{image.name}</span>
            );
          })}
        </div>
      )}
      <Progress>{label}</Progress>
    </div>
  );
}
