// Trusting a project: the dialog, the pieces that show trust in place, and helpers.

export { type ProjectAgents, useAgentNames, useProjectAgents } from "./agents";
export { CommandLine, ConfigPreview, Exact, problemsOf } from "./ConfigPreview";
export { lossOf, type TrustApi, type TrustLoss, TrustProvider, useTrust } from "./context";
export { PermissionRules, PreviewSummary } from "./Rules";
export {
  lostText,
  OriginBadge,
  RevokeTrustButton,
  reviewLabel,
  TrustBanner,
  TrustMarker,
  TrustRefusal,
  useProject,
} from "./TrustBanner";
export { NoAdmin, TrustDialog } from "./TrustDialog";
export {
  canonicalJson,
  cliCommand,
  isForbidden,
  isStalePreview,
  isTrusted,
  isTrustRefusal,
  isTrustRefusalFor,
  needsTrust,
  newIdempotencyKey,
  originLabel,
  type PreviewCounts,
  plural,
  previewCounts,
  replacesLabel,
  rulesByEffect,
  samePreview,
  shellQuote,
} from "./trust";
