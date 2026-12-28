import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { HudWindow } from "./components/HudWindow";
import "./App.css";

const isHudWindow = new URLSearchParams(window.location.search).get("window") === "hud";

if (isHudWindow) {
  document.documentElement.classList.add("hud-window");
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>{isHudWindow ? <HudWindow /> : <App />}</React.StrictMode>,
);
