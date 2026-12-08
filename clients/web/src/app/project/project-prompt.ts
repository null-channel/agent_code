// Project drafts live across navigation, one per repository (the key of its group, so every
// checkout's page shows the same draft). Serialize clipboard reads so consecutive pastes
// use the remaining size budget and appear in the order they were pasted.
import { useSyncExternalStore } from "react";
import { readImages } from "../../common/prompt/attachments";
import { type Draft, EMPTY_DRAFT } from "../../common/prompt/draft";

class ProjectPrompt {
  draft = EMPTY_DRAFT;
  problems: readonly string[] = [];
  pending: Promise<void> | null = null;
  private listeners = new Set<() => void>();

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  snapshot = () => this.draft;

  update(draft: Draft) {
    this.draft = draft;
    for (const listener of this.listeners) listener();
  }

  attach(files: File[]) {
    const read = async () => {
      const { added, problems } = await readImages(files, this.draft);
      if (this.pending === pending) this.pending = null;
      this.problems = problems;
      this.update({ ...this.draft, images: [...this.draft.images, ...added] });
    };
    const pending = (this.pending ?? Promise.resolve()).then(read);
    this.pending = pending;
  }
}

const prompts = new Map<string, ProjectPrompt>();

export function useProjectPrompt(id: string) {
  let prompt = prompts.get(id);
  if (prompt === undefined) {
    prompt = new ProjectPrompt();
    prompts.set(id, prompt);
  }
  useSyncExternalStore(prompt.subscribe, prompt.snapshot);
  return prompt;
}

export function forgetProjectPrompt(id: string) {
  prompts.delete(id);
}
