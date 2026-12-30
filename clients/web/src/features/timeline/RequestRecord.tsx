// The record of a request in the timeline: what was asked, what was chosen, and by which
// client. An open request is answered on its card, which another feature draws above the
// composer; here it leaves a marked slot (`data-request-slot`) that points there.

import type {
  Answer,
  Question,
  Request,
  Resolution,
  ResolvedBy,
  UnknownVariant,
} from "@agentcode/protocol";
import { isKnownRequest, isKnownResolution } from "@agentcode/protocol";
import { cx, Icon, Revealed } from "../../common";
import { isAsyncQuestion } from "../../common/requests";

type AnyRequest = Request | (Omit<Request, "kind"> & UnknownVariant<"kind">);

export function RequestRecord({ request }: { readonly request: Request }) {
  const req = request as AnyRequest;
  // The linked message already contains the question and its choices.
  const ongoing = isAsyncQuestion(request);
  const asked = ongoing && req.item_id ? "Question" : whatWasAsked(req);
  if (req.status === "open") {
    return (
      <div
        className="flex items-center gap-2 rounded border border-dashed border-accent px-2 py-1 text-xs text-accent"
        data-request-slot={req.id}
        data-request-status="open"
      >
        <Icon name="alert" size={14} className="shrink-0" />
        <span className="min-w-0 flex-1 truncate">
          <Revealed text={asked} />
        </span>
        <span className="shrink-0">
          {ongoing ? "Reply above the prompt" : "Waiting for an answer, above the prompt"}
        </span>
      </div>
    );
  }
  return (
    <div
      className={cx(
        "flex flex-wrap items-baseline gap-x-2 text-xs",
        req.status === "resolved" ? "text-muted" : "text-warn",
      )}
      data-request-record={req.id}
      data-request-status={req.status}
    >
      <span className="min-w-0 break-words">
        <Revealed text={asked} />
      </span>
      <span aria-hidden="true">→</span>
      <span className="font-medium text-fg" data-request-answer="">
        <Revealed text={answerText(req)} />
      </span>
      {req.resolved_by !== undefined && req.resolved_by !== null ? (
        <span>by {clientText(req.resolved_by)}</span>
      ) : null}
    </div>
  );
}

function whatWasAsked(req: AnyRequest): string {
  if (!isKnownRequest(req)) return `Request (${String(req.kind)})`;
  if (req.kind === "permission") return `Permission: ${req.permission.title}`;
  const qs = req.question.questions;
  if (qs.length === 1) return `Question: ${(qs[0] as Question).text}`;
  return `Questions: ${qs.map((q) => q.header ?? q.text).join("; ")}`;
}

function answerText(req: AnyRequest): string {
  if (req.status === "expired") return "Not answered (expired)";
  const res = req.resolution as Resolution | UnknownVariant<"type"> | undefined | null;
  if (res === undefined || res === null) {
    return req.status === "resolved" ? "Answered" : `Closed (${String(req.status)})`;
  }
  if (!isKnownResolution(res)) return `Answered (${String(res.type)})`;
  switch (res.type) {
    case "declined":
      return withNote("Declined", res.note);
    case "option": {
      const options =
        isKnownRequest(req) && req.kind === "permission" ? req.permission.options : [];
      const chosen = options.find((o) => o.id === res.option_id);
      if (res.option_id === "access.temporary" && chosen?.kind === "allow_session") {
        const minutes = res.note?.match(/^minutes=([1-9][0-9]*)$/)?.[1];
        if (minutes) return `Granted for ${minutes} minutes`;
        if (!res.note) return "Granted for this session";
      }
      return withNote(chosen?.label ?? res.option_id, res.note);
    }
    case "answers": {
      const questions =
        isKnownRequest(req) && req.kind === "question" ? req.question.questions : [];
      const parts: string[] = [];
      for (const q of questions) {
        const a = res.answers[q.id];
        if (a !== undefined) parts.push(answerOf(q, a, questions.length > 1));
      }
      return parts.length > 0 ? parts.join("; ") : "Skipped";
    }
    default:
      return "Answered";
  }
}

function answerOf(q: Question, a: Answer, labelled: boolean): string {
  const chosen = a.option_ids.map((id) => q.options?.find((o) => o.id === id)?.label ?? id);
  if (a.text !== undefined && a.text !== null && a.text !== "") {
    chosen.push(q.secret ? "(hidden)" : `"${a.text}"`);
  }
  const text = chosen.length > 0 ? chosen.join(", ") : "Skipped";
  return labelled ? `${q.header ?? q.text}: ${text}` : text;
}

function withNote(text: string, note: string | undefined | null): string {
  return note !== undefined && note !== null && note !== "" ? `${text} (${note})` : text;
}

function clientText(by: ResolvedBy): string {
  return by.kind !== undefined && by.kind !== null ? `${by.client} (${by.kind})` : by.client;
}
