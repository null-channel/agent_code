/** Joins class names, skipping empty, false, null and undefined. */
export function cx(...parts: (string | false | null | undefined)[]): string {
  return parts.filter((p) => typeof p === "string" && p !== "").join(" ");
}
