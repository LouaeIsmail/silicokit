import { Component, type ErrorInfo, type ReactNode } from "react";

export interface ErrorBoundaryProps {
  children: ReactNode;
}

interface ErrorBoundaryState {
  hasError: boolean;
  error: Error | null;
  componentStack: string | null;
}

/**
 * Top-level React error boundary preventing silent blank screens if an uncaught
 * rendering exception occurs inside the macOS WKWebView shell.
 */
export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  public constructor(props: ErrorBoundaryProps) {
    super(props);
    this.state = {
      hasError: false,
      error: null,
      componentStack: null,
    };
  }

  public static getDerivedStateFromError(error: Error): Partial<ErrorBoundaryState> {
    return { hasError: true, error };
  }

  public override componentDidCatch(error: Error, info: ErrorInfo): void {
    this.setState({
      hasError: true,
      error,
      componentStack: info.componentStack ?? null,
    });
    // Surface cleanly to stderr / Web Inspector without leaking any secrets.
    console.error("[SilicoKit] Uncaught UI render error:", error, info.componentStack);
  }

  public override render(): ReactNode {
    if (!this.state.hasError) {
      return this.props.children;
    }

    const message = this.state.error?.message ?? "Unexpected UI rendering error.";
    const stack = this.state.error?.stack ?? this.state.componentStack ?? "";

    return (
      <div
        role="alert"
        style={{
          minHeight: "100vh",
          display: "flex",
          alignItems: "center",
          justifyContent: "center",
          padding: "24px",
          backgroundColor: "var(--sk-bg-canvas, #F6F7F9)",
          color: "var(--sk-text-primary, #1F2328)",
          fontFamily: "var(--sk-font-sans, -apple-system, BlinkMacSystemFont, sans-serif)",
        }}
      >
        <div
          style={{
            maxWidth: "640px",
            width: "100%",
            padding: "20px",
            borderRadius: "8px",
            border: "1px solid var(--sk-border-default, #D0D7DE)",
            backgroundColor: "var(--sk-bg-surface, #FFFFFF)",
            display: "flex",
            flexDirection: "column",
            gap: "12px",
          }}
        >
          <h1 style={{ margin: 0, fontSize: "16px", fontWeight: 600, color: "var(--sk-text-primary, #1F2328)" }}>
            Something went wrong
          </h1>
          <p style={{ margin: 0, fontSize: "13px", color: "var(--sk-text-secondary, #57606A)" }}>
            {message}
          </p>
          {stack && (
            <pre
              style={{
                margin: 0,
                padding: "10px",
                borderRadius: "6px",
                backgroundColor: "var(--sk-bg-canvas, #F6F7F9)",
                color: "var(--sk-text-primary, #1F2328)",
                border: "1px solid var(--sk-border-subtle, #E5E9F0)",
                fontSize: "11px",
                overflowX: "auto",
                maxHeight: "200px",
                fontFamily: "var(--sk-font-mono, ui-monospace, SFMono-Regular, monospace)",
              }}
            >
              {stack}
            </pre>
          )}
          <div style={{ display: "flex", gap: "8px" }}>
            <button
              type="button"
              onClick={() => this.setState({ hasError: false, error: null, componentStack: null })}
              style={{
                padding: "6px 12px",
                borderRadius: "6px",
                border: "1px solid var(--sk-border-default, #D0D7DE)",
                backgroundColor: "var(--sk-bg-surface, #FFFFFF)",
                color: "var(--sk-text-primary, #1F2328)",
                fontSize: "12px",
                fontWeight: 500,
                cursor: "pointer",
              }}
            >
              Try Recovering View
            </button>
            <button
              type="button"
              onClick={() => window.location.reload()}
              style={{
                padding: "6px 12px",
                borderRadius: "6px",
                border: "none",
                backgroundColor: "var(--sk-accent-btn-bg, #22786A)",
                color: "var(--sk-accent-btn-fg, #FFFFFF)",
                WebkitTextFillColor: "var(--sk-accent-btn-fg, #FFFFFF)",
                fontSize: "12px",
                fontWeight: 600,
                cursor: "pointer",
              }}
            >
              Reload Window
            </button>
          </div>
        </div>
      </div>
    );
  }
}
