import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { initAppearance } from "./appearance";
import App from "./App";
import { DocumentViewer } from "./components/ade/DocumentViewer";

initAppearance();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
    <DocumentViewer />
  </StrictMode>
);
