import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@silicokit/ui/tokens.css";
import "./styles/workbench.css";
import { App } from "./App.js";
import { ErrorBoundary } from "./components/ErrorBoundary.js";

const root = document.getElementById("root");
if (!root) {
  throw new Error("Root element #root not found");
}

createRoot(root).render(
  <StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </StrictMode>,
);
