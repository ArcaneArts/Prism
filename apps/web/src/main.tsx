// Must be first: installs window.__PRISM_PLATFORM__ (desktop/mobile) before the stores evaluate.
import "./lib/platformInit";
import React from "react";
import ReactDOM from "react-dom/client";
import { QueryClientProvider } from "@tanstack/react-query";
import { ArtworkContext, createArtworkLoader } from "@prism/ui";
import { App } from "./App";
import { prismClient } from "./lib/store";
import { listenForProfileSwitches, useSessionView } from "./lib/sessionView";
import { initTheme } from "./lib/theme";
import "./index.css";

initTheme();

function SessionApp() {
  React.useEffect(listenForProfileSwitches, []);
  const { queries, generation } = useSessionView();
  const artwork = React.useMemo(() => createArtworkLoader(
    url => prismClient.relayArtworkPath(url) !== null,
    (url, signal) => prismClient.loadRelayArtwork(url, signal),
  ), [generation]);
  return (
    <QueryClientProvider key={generation} client={queries}>
      <ArtworkContext.Provider value={artwork}>
        <App />
      </ArtworkContext.Provider>
    </QueryClientProvider>
  );
}

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <SessionApp />
  </React.StrictMode>
);
