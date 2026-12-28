import { useId } from "react";

/** Blank lets the server choose origin's default, falling back to the current checkout. */
export function WorktreeBase({
  value,
  onChange,
  disabled,
}: {
  value: string;
  onChange: (value: string) => void;
  disabled?: boolean;
}) {
  const list = useId();
  return (
    <label className="flex flex-wrap items-center gap-1.5 text-sm">
      Start from
      <input
        className="min-w-0 flex-1 rounded-md border border-line bg-surface px-2 py-1 text-sm text-fg"
        list={list}
        value={value}
        disabled={disabled}
        onChange={(event) => onChange(event.target.value)}
        placeholder="Remote default or HEAD"
        title="Enter HEAD for the current checkout, or a branch, tag or commit"
        spellCheck={false}
        autoCapitalize="none"
      />
      <datalist id={list}>
        <option value="HEAD">Current checkout</option>
      </datalist>
    </label>
  );
}
