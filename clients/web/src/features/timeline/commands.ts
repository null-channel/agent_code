// Display only. The original string is always used for copying and for tool input.
// A terminal has one output stream and exit code, even for a chain of commands.
interface CommandLine {
  readonly prompt: "$" | "&&" | "||";
  readonly text: string;
}

// Bound the work and number of rows for untrusted terminal input.
const MAX_SCRIPT = 20_000;
const MAX_LINES = 100;

// Only unwrap a familiar shell with one quoted script. Extra arguments can set
// $0, $1, ... so leave the invocation intact in that case.
function shellScript(command: string): string {
  const prefix = /^(?:\/(?:usr\/)?bin\/)?(?:ba|da|z|k)?sh[ \t]+(?:-l[ \t]+)?-l?c[ \t]+/.exec(
    command,
  );
  if (!prefix) return command;
  const arg = command.slice(prefix[0].length);
  if (/^"(?:[^"\\]|\\[\s\S])*"$/.test(arg)) {
    return arg.slice(1, -1).replace(/\\(["\\$`])/g, "$1");
  }
  // Both 'a'\''b' and 'a'"'"'b' encode a'b.
  if (/^'(?:[^']|'\\''|'"'"')*'$/.test(arg)) {
    return arg.slice(1, -1).replace(/'\\''|'"'"'/g, "'");
  }
  return command;
}

/** Split simple shell lists, keeping pipelines and nested expressions together.
 * Leave control flow and uncertain syntax as a single script. */
export function commandLines(command: string): CommandLine[] {
  if (command.length > MAX_SCRIPT) return [{ prompt: "$", text: command }];
  const script = shellScript(command);
  const whole: CommandLine[] = [{ prompt: "$", text: script }];
  const lines: CommandLine[] = [];
  const stack: string[] = [];
  let start = 0;
  let prompt: CommandLine["prompt"] = "$";

  for (let i = 0; i < script.length; i++) {
    const ch = script[i];
    const next = script[i + 1];
    const end = stack.at(-1);
    if (ch === end) {
      stack.pop();
      continue;
    }
    if (end === "'") continue;
    if (ch === "\\") {
      i++;
      continue;
    }
    if (ch === "$" && (next === "(" || next === "{")) {
      stack.push(next === "(" ? ")" : "}");
      i++;
      continue;
    }
    if (ch === "`") {
      stack.push("`");
      continue;
    }
    if (end === '"' || end === "`") continue;
    if (ch === "$" && next === "'") return whole; // ANSI-C quoting has its own escapes.
    if (ch === "'" || ch === '"') {
      stack.push(ch);
      continue;
    }
    if (ch === "(" || ch === "{") {
      stack.push(ch === "(" ? ")" : "}");
      continue;
    }
    if (ch === ")" || ch === "}" || ch === "#" || (ch === "<" && next === "<")) return whole;
    if (stack.length > 0) continue;

    const conditional = (ch === "&" || ch === "|") && next === ch;
    if (ch !== ";" && ch !== "\n" && !conditional) continue;
    // Strip shell whitespace only. Unicode whitespace may be part of an argument.
    let stop = i;
    while (stop > start && (script[stop - 1] === " " || script[stop - 1] === "\t")) stop--;
    if (stop === start && ch === "\n") {
      start = i + 1;
      continue;
    }
    if (ch === "\n" && script[stop - 1] === "|") continue;
    if (stop === start || lines.length >= MAX_LINES || script[stop - 1] === "\\") return whole;
    const text = script.slice(start, stop).replace(/^[ \t]+/, "");
    lines.push({ prompt, text });
    prompt = conditional ? (ch === "&" ? "&&" : "||") : "$";
    if (conditional) i++;
    start = i + 1;
  }

  if (stack.length || !lines.length) return whole;
  const last = script.slice(start).replace(/^[ \t]+/, "");
  if (last && lines.length >= MAX_LINES) return whole;
  if (last) lines.push({ prompt, text: last });
  else if (prompt !== "$") return whole;
  if (lines.some(({ text }) => /^(?:if|for|while|until|case|select|function)\b/.test(text))) {
    return whole;
  }
  return lines;
}
