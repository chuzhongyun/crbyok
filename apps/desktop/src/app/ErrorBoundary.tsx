import { Component, type ErrorInfo, type ReactNode } from "react";

type Props = {
  children: ReactNode;
  /** Clearing the error when the user navigates somewhere else. */
  resetKey?: string;
};

type State = { error: Error | null };

/**
 * Last line of defence for a render failure in a lazily loaded page.
 *
 * Without it a single broken route unmounts the whole window and leaves a
 * blank WebView. The boundary shows the message and a reload action; it resets
 * on navigation so a different page can still render.
 */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("page render failed", error, info.componentStack);
  }

  componentDidUpdate(previous: Props) {
    if (previous.resetKey !== this.props.resetKey && this.state.error) {
      this.setState({ error: null });
    }
  }

  render() {
    if (!this.state.error) return this.props.children;
    return (
      <div role="alert" style={{ padding: 24, fontFamily: "var(--oa-ui-font)" }}>
        <h1 style={{ margin: "0 0 8px", fontSize: 16 }}>{t("页面加载失败")}</h1>
        <p style={{ margin: "0 0 12px", opacity: 0.8 }}>
          {t("界面遇到未处理的错误，可以刷新窗口重试。")}
        </p>
        <pre style={{ whiteSpace: "pre-wrap", margin: "0 0 12px", fontSize: 12 }}>
          {this.state.error.message}
        </pre>
        <button type="button" onClick={() => window.location.reload()} style={{ padding: "6px 12px" }}>
          {t("刷新窗口")}
        </button>
      </div>
    );
  }
}
