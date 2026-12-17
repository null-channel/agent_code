// Shared pieces for the frame and every feature. Features import from here
// (`import { Button, Markdown, useCapability } from "../../common"`), not from each other.

export { navigate, pathOf, routeFocusesMain } from "../app/router";
export { APP_VERSION } from "../app/version";
export { CodeBlock, type CodeBlockProps, HIGHLIGHT_LIMIT } from "./code/CodeBlock";
export {
  type Highlighter,
  loadHighlighter,
  type Root as HighlightTree,
  renderHast,
} from "./code/highlight";
export { Button, type ButtonProps, buttonClass, IconButton } from "./components/Button";
export { cx } from "./components/cx";
export { Dialog, type DialogProps } from "./components/Dialog";
export { ErrorBoundary, type ErrorBoundaryProps } from "./components/ErrorBoundary";
export {
  inputClass,
  SelectField,
  type SelectFieldProps,
  TextAreaField,
  type TextAreaFieldProps,
  TextField,
  type TextFieldProps,
} from "./components/Field";
export { Link } from "./components/Link";
export { Menu, type MenuItem, type MenuProps } from "./components/Menu";
export { PathField, type PathFieldProps } from "./components/PathField";
export { RelativeTime } from "./components/RelativeTime";
export { SCROLL_FOCUS, ScrollArea, type ScrollAreaProps } from "./components/ScrollArea";
export { StatusBadge, StatusDot, statusLabel } from "./components/StatusBadge";
export { type TabItem, TabPanel, Tabs, type TabsProps } from "./components/Tabs";
export { Tooltip, type TooltipProps } from "./components/Tooltip";
export {
  AT_END_SLACK,
  FLAT_LIMIT,
  VirtualList,
  type VirtualListHandle,
  type VirtualListProps,
} from "./components/VirtualList";
export { queueFirstPrompt, takeFirstPrompt } from "./first-prompt";
export * from "./format";
export {
  type Action,
  actionErrorMessage,
  OLDER_SERVER,
  useAction,
} from "./hooks/action";
export {
  useApp,
  useClient,
  useConnectionInfo,
  useConnectionStatus,
  useOpenRequests,
  useServerView,
  useSessionView,
  useStore,
} from "./hooks/app";
export {
  type BooleanCapability,
  hasCapability,
  hasScope,
  type LevelCapability,
  supportsPermissionMode,
  useCapability,
} from "./hooks/capabilities";
export { focusMainArea, isTextField, useFocusRescue } from "./hooks/focus";
export {
  type FocusTrapOptions,
  topTrap,
  useFocusTrap,
  wouldLeaveTrap,
} from "./hooks/focus-trap";
export { NOW_TICK, useNow } from "./hooks/now";
export { type ScrollAreaProps as ScrollAreaAttributes, useScrollArea } from "./hooks/scroll-area";
export { useHost, useWording } from "./host";
export {
  Icon,
  type IconName,
  type IconProps,
  ToolKindIcon,
  toolKindIcon,
  toolKindLabel,
} from "./icons/icons";
export { Markdown, type MarkdownProps, preloadMarkdown } from "./markdown/Markdown";
export { EXTERNAL_LINK, safeUrl } from "./markdown/safe-url";
export { UntrustedLink, type UntrustedLinkProps } from "./markdown/UntrustedLink";
export { ExactText, type ExactTextProps, Revealed, useOverflows } from "./text/Revealed";
export {
  countHidden,
  type HiddenMark,
  type RevealedPiece,
  type RevealOptions,
  revealPieces,
  revealPlain,
  SPACE_RUN,
} from "./text/reveal";
export * from "./trust";
