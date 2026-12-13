import { Component, type ReactNode } from "react";

/**
 * Catches an error thrown while a page renders and shows it with a way back,
 * instead of React removing the whole screen (a blank window with no way to
 * tell why). `resetKey` (the page address) clears the error when the user
 * moves to another page.
 * Used by: app/App.tsx (around the pages).
 */
export class PageGuard extends Component<{ resetKey: string; children: ReactNode }, { error: Error | null; key: string }> {
  state = { error: null as Error | null, key: this.props.resetKey };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  // A new address: start over without the old error.
  static getDerivedStateFromProps(props: { resetKey: string }, state: { error: Error | null; key: string }) {
    return props.resetKey === state.key ? null : { error: null, key: props.resetKey };
  }

  componentDidCatch(error: Error) {
    console.error("page error", error);
  }

  render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <div className="empty">
        <p>이 화면을 여는 중 문제가 생겼습니다.</p>
        <p className="faint small" style={{ whiteSpace: "pre-wrap" }}>{String(error.message || error)}</p>
        <button className="btn" onClick={() => this.setState({ error: null })}>다시 시도</button>
      </div>
    );
  }
}
