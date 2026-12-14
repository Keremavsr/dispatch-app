import { Component, type ReactNode } from "react";

/** Keeps an error inside one part of the window. Without it React unmounts the whole app and leaves a black screen. */
export class ErrorBoundary extends Component<{ name: string; fallback?: ReactNode; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  componentDidCatch(error: unknown) { console.error(`[${this.props.name}] hidden after an error:`, error); }
  render() { return this.state.failed ? this.props.fallback ?? null : this.props.children; }
}
