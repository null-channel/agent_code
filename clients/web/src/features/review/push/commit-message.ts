// A suggestion only. Never rewrite a message the user has edited.
const types: readonly [RegExp, string][] = [
  [/^(fix|repair|resolve|prevent|correct|bugfix)\b/i, "fix"],
  [/^(?:(?:add|update) )?(docs?|document|documentation|readme)\b/i, "docs"],
  [/^(?:(?:add|update) )?(tests?|testing)\b/i, "test"],
  [/^(add|implement|introduce|enable|support|show|improve)\b/i, "feat"],
  [/^(refactor|reorganize|simplify)\b/i, "refactor"],
  [/^(optimize|speed up)\b/i, "perf"],
];

export function suggestCommitMessage(title?: string): string {
  const subject = title?.trim();
  if (!subject) return "chore: update session files";
  // Keep existing types (including custom ones), scopes and breaking-change markers.
  if (/^[\w-]+(?:\([^)\n]+\))?!?:[ \t]+\S/.test(subject)) return subject;

  const type = types.find(([pattern]) => pattern.test(subject))?.[1] ?? "chore";
  // Turn title case into a sentence without lowercasing acronyms or code identifiers.
  const titleCase = subject.split(" ").every((word) => /^[A-Z]/.test(word));
  const words = titleCase ? /\b[A-Z][a-z]+\b/g : /^[A-Z][a-z]+\b/;
  const description = subject.replace(words, (word) => word.toLowerCase());
  return `${type}: ${description}`;
}
