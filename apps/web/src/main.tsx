// Must be first: installs window.__PRISM_PLATFORM__ (desktop/mobile) before the stores evaluate.
import "./lib/platformInit";
import React from "react";
import ReactDOM from "react-dom/client";
import { QueryClientProvider } from "@tanstack/react-query";
import { App } from "./App";
import { useSessionView } from "./lib/sessionView";
import { initTheme } from "./lib/theme";
import "./index.css";

initTheme();

function SessionApp() {
  const { queries, generation } = useSessionView();
  return (
    <QueryClientProvider key={generation} client={queries}>
      <App />
    </QueryClientProvider>
  );
}

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <SessionApp />
  </React.StrictMode>
);
