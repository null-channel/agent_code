// Contains a failure to one part of the page. A feature component that throws while
// rendering (or a lazy chunk that cannot be loaded) shows a short notice in its own place
// instead of unmounting the whole app. The error is logged to the console only.

import { Component, type ErrorInfo, type ReactNode } from "react";

export interface ErrorBoundaryProps {
  /** What failed, for the notice: "The timeline", "This page". */
  readonly label?: string;
  /** Shown instead of the default notice. */
  readonly fallback?: ReactNode | ((error: Error, reset: () => void) => ReactNode);
  /** When any of these change identity, a failed boundary tries again. */
  readonly resetKeys?: readonly unknown[];
  readonly children?: ReactNode;
}

interface State {
  readonly error: Error | null;
  readonly keys: readonly unknown[] | undefined;
}

function sameKeys(a: readonly unknown[] | undefined, b: readonly unknown[] | undefined): boolean {
  if (a === b) return true;
  if (a === undefined || b === undefined || a.length !== b.length) return false;
  return a.every((x, i) => Object.is(x, b[i]));
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, State> {
  override state: State = { error: null, keys: this.props.resetKeys };

  static getDerivedStateFromError(error: unknown): Partial<State> {
    return { error: error instanceof Error ? error : new Error(String(error)) };
  }

  static getDerivedStateFromProps(props: ErrorBoundaryProps, state: State): Partial<State> | null {
    if (sameKeys(props.resetKeys, state.keys)) return null;
    return { error: null, keys: props.resetKeys };
  }

  override componentDidCatch(error: unknown, info: ErrorInfo): void {
    console.error(`[agentcode] ${this.props.label ?? "A part of the page"} failed:`, error, info);
  }

  private readonly reset = () => this.setState({ error: null });

  override render(): ReactNode {
    const { error } = this.state;
    if (error === null) return this.props.children;
    const { fallback, label } = this.props;
    if (typeof fallback === "function") return fallback(error, this.reset);
    if (fallback !== undefined) return fallback;
    return (
      <div role="alert" className="m-2 rounded-md border border-danger/40 p-3 text-sm">
        <p className="font-medium text-danger">{label ?? "This part of the page"} failed.</p>
        <p className="mt-1 break-words text-xs text-muted">{error.message}</p>
        <button type="button" className="mt-2 text-xs text-accent underline" onClick={this.reset}>
          Try again
        </button>
      </div>
    );
  }
}
