import React from "react";
import { createRoot } from "react-dom/client";
import "@xterm/xterm/css/xterm.css";
import "@fontsource/geist/400.css";
import "@fontsource/geist/500.css";
import "@fontsource/geist/600.css";
import "@fontsource/geist-mono/400.css";
import "@fontsource/geist-mono/700.css";
import "@fontsource/barlow-condensed/600.css";
import "@fontsource/barlow-condensed/700.css";
import "./theme/tokens.css";
import "./style.css";
import "./theme/courier.css";
import { App } from "./views/App";
import { DictationOverlay } from "./voice/DictationOverlay";
import { BellyflopLive } from "./views/BellyflopLive";
import { RemoteGate } from "./views/Remote";
import { startI18n } from "./lib/i18n";
import { applyTheme, loadTheme, syncThemeFromMain } from "./theme/theme";
import { startBootGuard } from "./theme/boot";
import { startGlider } from "./theme/glider";

// The same bundle serves the voice overlay window (#overlay) opened by the global shortcut.
const live = window.location.hash === "#bellyflop-live";
const overlay = window.location.hash === "#overlay" || live;
if (overlay) document.documentElement.classList.add("overlay-window");
startI18n();
// Set while the window is dragged: animations and scenes hold still (style.css, office/frameCap.ts).
if (!overlay) (window as any).army?.on?.("win-moving", (on: boolean) => document.documentElement.classList.toggle("win-moving", on));
applyTheme(loadTheme());
void syncThemeFromMain();
createRoot(document.getElementById("root")!).render(live ? <BellyflopLive /> : overlay ? <DictationOverlay /> : <RemoteGate><App /></RemoteGate>);

// The loader stays up until App signals that workspace data and initial heavy views are ready (with a 20 s safety timeout).
if (!overlay) startBootGuard(20000);
if (!overlay) startGlider();
