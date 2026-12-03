// One value from a project's files, drawn exactly: in character order, with hidden
// characters, line breaks and tabs marked (`Revealed exact breaks`), the components the
// approval cards use.

import { cx } from "../components/cx";
import { copyRaw } from "../text/copy";
import { Revealed } from "../text/Revealed";

/**
 * A value from a project's files, drawn exactly. With `copyable`, copying a selection inside
 * it copies the real characters, not the labels of the markers (for a command to paste), and
 * a click selects all of it: a triple click would stop at the first marker.
 */
export function Exact({
  text,
  className,
  copyable,
}: {
  readonly text: string;
  readonly className?: string;
  readonly copyable?: boolean;
}) {
  return (
    <code
      className={cx("font-mono text-xs break-all", copyable === true && "select-all", className)}
      onCopy={copyable === true ? copyRaw : undefined}
    >
      {text === "" ? (
        <span className="text-muted italic">(empty)</span>
      ) : (
        <Revealed exact breaks text={text} />
      )}
    </code>
  );
}
