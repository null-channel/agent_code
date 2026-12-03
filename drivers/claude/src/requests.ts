// Permission and question requests. The SDK calls `canUseTool` when a tool call needs the
// person: the built-in `AskUserQuestion` tool becomes a `question` request, every other tool a
// `permission` request whose options are allow once, one option per suggestion the SDK offers
// (allow always, or for the session, as the suggestion's destination says), and deny. The
// person's answer goes back as the `canUseTool` result; a denial note is the message Claude sees.
//
// A request carries everything that will be done: the title is one line, and the description
// holds the complete call (every line of a command, the whole change to a file, the full URL, an
// MCP tool's server and input, any other tool's name and input; see ./describe.ts). Before the
// request opens, the tool call item it links to is in progress and shows the same input.

import { fitJson, invalidParams, notFound, type SessionEmitter } from "@agentcode/driver-sdk";
import type { DriverRequest, PermissionOption, Question, Resolution } from "@agentcode/protocol";
import type {
  CanUseTool,
  PermissionResult,
  PermissionUpdate,
} from "@anthropic-ai/claude-agent-sdk";
import { describeCall, oneLine } from "./describe.js";
import { DESCRIPTION_BUDGET, fitDescription } from "./limits.js";
import { toolTitle } from "./tools.js";
import { messageOf } from "./util.js";

type Input = Record<string, unknown>;
type CanUseToolOptions = Parameters<CanUseTool>[2];

interface Pending {
  kind: "permission" | "question";
  input: Input;
  suggestions: PermissionUpdate[];
  questions: Input[];
  finish: (result: PermissionResult) => void;
}

/** What the broker needs from the session. */
export interface BrokerHooks {
  /** Hears the tool-use id of every call the person refused. */
  denied(toolUseId: string): void;
  /**
   * Makes sure the call's tool call item is in progress and shows `input`. Returns false when
   * there is no item to link to.
   */
  showCall(toolUseId: string, toolName: string, input: Input): boolean;
  /** Why no request may be opened now (Claude is answering a turn that ended), if so. */
  refusal(): string | undefined;
}

const ALLOW = "allow";
const DENY = "deny";
const ALWAYS = "always-";

/** Opens requests for `canUseTool` calls and answers them. */
export class RequestBroker {
  private readonly pending = new Map<string, Pending>();

  constructor(
    private readonly events: SessionEmitter,
    private readonly hooks: BrokerHooks,
  ) {}

  /** The `canUseTool` callback for `query()`. */
  readonly canUseTool: CanUseTool = async (toolName, input, options) => {
    if (options.signal.aborted) return deny("The request was cancelled.", true);
    // Claude sends the message with the call before it asks; let the session map what already
    // arrived first (the call's item, the prompt being answered) before deciding.
    await new Promise<void>((resolve) => setImmediate(resolve));
    if (!this.events.alive) return deny("The session is closing.");
    if (options.signal.aborted) return deny("The request was cancelled.", true);
    const refusal = this.hooks.refusal();
    if (refusal !== undefined) return deny(refusal);
    const id = `${toolName === "AskUserQuestion" ? "q" : "p"}-${options.requestId}`;
    const request =
      toolName === "AskUserQuestion"
        ? questionRequest(id, input)
        : permissionRequest(id, toolName, input, options);
    // The item first, showing the input that will run, so a client shows the two together.
    if (this.hooks.showCall(options.toolUseID, toolName, input)) {
      request.item_id = options.toolUseID;
    }
    return new Promise<PermissionResult>((resolve) => {
      const finish = (result: PermissionResult) => {
        if (!this.pending.delete(id)) return;
        if (result.behavior === "deny") this.hooks.denied(options.toolUseID);
        resolve(result);
      };
      this.pending.set(id, {
        kind: request.kind === "question" ? "question" : "permission",
        input,
        suggestions: usableSuggestions(options),
        questions: request.kind === "question" ? questionsOf(input) : [],
        finish,
      });
      options.signal.addEventListener("abort", () => {
        if (!this.pending.has(id)) return;
        this.events.requestWithdrawn(id);
        finish(deny("The request was cancelled.", true));
      });
      try {
        this.events.requestOpened(request);
      } catch (err) {
        // Never left waiting on a request nobody can see.
        this.pending.delete(id);
        resolve(deny(`The request could not be shown: ${messageOf(err)}`));
      }
    });
  };

  /** Answers an open request. Throws `not_found` when it is not open. */
  resolve(requestId: string, resolution: Resolution): void {
    const p = this.pending.get(requestId);
    if (p === undefined || !this.events.isRequestOpen(requestId)) {
      throw notFound(`request ${requestId} is not open`);
    }
    const result =
      p.kind === "question" ? answerQuestion(p, resolution) : answerPermission(p, resolution);
    this.events.requestResolved(requestId);
    p.finish(result);
  }

  /** Withdraws every open request (interrupt, close) and tells Claude to stop. */
  withdrawAll(): void {
    for (const [id, p] of [...this.pending]) {
      this.events.requestWithdrawn(id);
      p.finish(deny("The person interrupted the turn.", true));
    }
  }

  /** Drops every open request without events (the session died). */
  abandon(): void {
    for (const p of [...this.pending.values()]) p.finish(deny("The session ended.", true));
  }
}

function deny(message: string, interrupt = false): PermissionResult {
  return interrupt ? { behavior: "deny", message, interrupt } : { behavior: "deny", message };
}

function usableSuggestions(options: CanUseToolOptions): PermissionUpdate[] {
  if (options.suppressAlwaysAllowRule === true) return [];
  return (options.suggestions ?? []).filter(
    (s) =>
      s.type === "setMode" ||
      s.type === "addDirectories" ||
      (s.type === "addRules" && s.behavior === "allow"),
  );
}

function permissionRequest(
  id: string,
  toolName: string,
  input: Input,
  options: CanUseToolOptions,
): DriverRequest {
  const opts: PermissionOption[] = [{ id: ALLOW, kind: "allow_once", label: "Allow" }];
  for (const [i, s] of usableSuggestions(options).entries()) {
    opts.push(suggestionOption(s, `${ALWAYS}${i}`));
  }
  opts.push({ id: DENY, kind: "deny", label: "Deny" });
  const own = toolTitle(toolName, input);
  const sdkTitle = options.title === undefined ? undefined : oneLine(options.title, 200).text;
  const title = own ?? sdkTitle ?? oneLine(`Use ${options.displayName ?? toolName}`, 200).text;
  // Claude's own sentence goes in full in the description whenever the title is not exactly it
  // (our title was used, or its sentence was flattened or cut to one line).
  const details = [
    options.title !== undefined && title !== options.title ? options.title : undefined,
    options.description,
    options.decisionReason,
    options.blockedPath && `Path: ${options.blockedPath}`,
  ].filter((d): d is string => typeof d === "string" && d !== "");
  const full = describeCall(toolName, input, options.mcpServer);
  return {
    id,
    liveness: "live",
    kind: "permission",
    permission: {
      title,
      options: opts,
      description: fitDescription([...new Set(details), full].join("\n\n")),
    },
  };
}

function suggestionOption(s: PermissionUpdate, id: string): PermissionOption {
  const session = s.destination === "session" || s.destination === "cliArg";
  const kind = session ? "allow_session" : "allow_always";
  const scope = session ? " for this session" : "";
  switch (s.type) {
    case "addRules": {
      const rules = s.rules
        .map((r) => (r.ruleContent ? `${r.toolName}(${r.ruleContent})` : r.toolName))
        .join(", ");
      return { id, kind, label: session ? `Allow ${rules}${scope}` : `Always allow ${rules}` };
    }
    case "addDirectories":
      return {
        id,
        kind,
        label: `Allow access to ${s.directories.join(", ")}${session ? scope : " from now on"}`,
      };
    case "setMode":
      return {
        id,
        kind,
        label:
          s.mode === "acceptEdits" ? `Allow all edits${scope}` : `Switch to ${s.mode} mode${scope}`,
      };
    default:
      return { id, kind, label: `Always allow${scope}` };
  }
}

function answerPermission(p: Pending, resolution: Resolution): PermissionResult {
  if (resolution.type === "answers") throw invalidParams("a permission request takes an option");
  if (resolution.type !== "option") return deny(resolution.note ?? "The person declined.");
  const id = resolution.option_id;
  if (id === ALLOW) return { behavior: "allow", updatedInput: p.input };
  if (id === DENY) return deny(resolution.note ?? "The person denied this.");
  const suggestion = id.startsWith(ALWAYS)
    ? p.suggestions[Number(id.slice(ALWAYS.length))]
    : undefined;
  if (suggestion === undefined) throw invalidParams(`option ${id} is not offered`);
  return { behavior: "allow", updatedInput: p.input, updatedPermissions: [suggestion] };
}

function questionsOf(input: Input): Input[] {
  return Array.isArray(input.questions)
    ? input.questions.filter((q): q is Input => typeof q === "object" && q !== null)
    : [];
}

function questionRequest(id: string, input: Input): DriverRequest {
  const questions: Question[] = questionsOf(input).map((q, i) => {
    const options = Array.isArray(q.options) ? (q.options as Input[]) : [];
    const question: Question = {
      id: `q${i}`,
      text: typeof q.question === "string" ? q.question : "",
      multi: q.multiSelect === true,
      allow_other: true,
      secret: false,
      options: options.map((o, j) => {
        const opt: { id: string; label: string; description?: string } = {
          id: `o${j}`,
          label: typeof o.label === "string" ? o.label : "",
        };
        const detail = [
          typeof o.description === "string" ? o.description : "",
          typeof o.preview === "string" && o.preview !== "" ? `Preview:\n${o.preview}` : "",
        ]
          .filter((d) => d !== "")
          .join("\n\n");
        if (detail !== "") opt.description = detail;
        return opt;
      }),
    };
    if (typeof q.header === "string" && q.header !== "") question.header = q.header;
    return question;
  });
  // Only an absurdly large question is shortened; the marker in the text says so.
  const prompt = fitJson({ questions }, DESCRIPTION_BUDGET).value;
  return { id, liveness: "live", kind: "question", question: prompt };
}

function answerQuestion(p: Pending, resolution: Resolution): PermissionResult {
  if (resolution.type === "option") throw invalidParams("a question request takes answers");
  if (resolution.type !== "answers") {
    return deny(resolution.note ?? "The person dismissed the question without answering.");
  }
  const answers: Record<string, string> = {};
  p.questions.forEach((q, i) => {
    const answer = resolution.answers[`q${i}`];
    if (answer === undefined || typeof q.question !== "string") return;
    const options = Array.isArray(q.options) ? (q.options as Input[]) : [];
    const labels = answer.option_ids.map((oid) => {
      const label = options[Number(oid.slice(1))]?.label;
      if (!oid.startsWith("o") || typeof label !== "string") {
        throw invalidParams(`option ${oid} is not offered for question q${i}`);
      }
      return label;
    });
    if (answer.text !== undefined && answer.text !== "") labels.push(answer.text);
    if (labels.length === 0) return;
    // The tool takes one string per question; multi-select answers are comma-separated.
    answers[q.question] = labels.join(", ");
  });
  return { behavior: "allow", updatedInput: { ...p.input, answers } };
}
