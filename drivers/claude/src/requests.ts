// Permission and question requests. The SDK calls `canUseTool` when a tool call needs the
// person: the built-in `AskUserQuestion` tool becomes a `question` request, every other tool a
// `permission` request whose options are allow once, one option per suggestion the SDK offers
// (allow always, or for the session, as the suggestion's destination says), and deny. The
// person's answer goes back as the `canUseTool` result; a denial note is the message Claude sees.

import { invalidParams, notFound, type SessionEmitter } from "@agentcode/driver-sdk";
import type { DriverRequest, PermissionOption, Question, Resolution } from "@agentcode/protocol";
import type {
  CanUseTool,
  PermissionResult,
  PermissionUpdate,
} from "@anthropic-ai/claude-agent-sdk";
import { toolTitle } from "./tools.js";

type Input = Record<string, unknown>;
type CanUseToolOptions = Parameters<CanUseTool>[2];

interface Pending {
  kind: "permission" | "question";
  input: Input;
  suggestions: PermissionUpdate[];
  questions: Input[];
  finish: (result: PermissionResult) => void;
}

const ALLOW = "allow";
const DENY = "deny";
const ALWAYS = "always-";

/** Opens requests for `canUseTool` calls and answers them. */
export class RequestBroker {
  private readonly pending = new Map<string, Pending>();

  /** `onDenied` hears the tool-use id of every call the person refused. */
  constructor(
    private readonly events: SessionEmitter,
    private readonly onDenied: (toolUseId: string) => void,
  ) {}

  /** The `canUseTool` callback for `query()`. */
  readonly canUseTool: CanUseTool = (toolName, input, options) => {
    if (!this.events.alive) return Promise.resolve(deny("The session is closing."));
    if (options.signal.aborted) return Promise.resolve(deny("The request was cancelled.", true));
    const id = `${toolName === "AskUserQuestion" ? "q" : "p"}-${options.requestId}`;
    const request =
      toolName === "AskUserQuestion"
        ? questionRequest(id, input)
        : permissionRequest(id, toolName, input, options);
    if (this.events.seen(options.toolUseID)) request.item_id = options.toolUseID;
    return new Promise<PermissionResult>((resolve) => {
      const finish = (result: PermissionResult) => {
        if (!this.pending.delete(id)) return;
        if (result.behavior === "deny") this.onDenied(options.toolUseID);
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
      this.events.requestOpened(request);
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
  const title =
    options.title ?? toolTitle(toolName, input) ?? `Use ${options.displayName ?? toolName}`;
  const details = [
    options.description ?? options.decisionReason,
    options.blockedPath && `Path: ${options.blockedPath}`,
  ]
    .filter((d): d is string => typeof d === "string" && d !== "")
    .join("\n");
  const request: DriverRequest = {
    id,
    liveness: "live",
    kind: "permission",
    permission: { title, options: opts },
  };
  if (details !== "") request.permission.description = details;
  return request;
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
        if (typeof o.description === "string" && o.description !== "")
          opt.description = o.description;
        return opt;
      }),
    };
    if (typeof q.header === "string" && q.header !== "") question.header = q.header;
    return question;
  });
  return { id, liveness: "live", kind: "question", question: { questions } };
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
