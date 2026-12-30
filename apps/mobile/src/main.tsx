import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { setLocalName } from "./state/preferences";
import "./styles.css";

async function boot() {
  if (isTauri()) setLocalName(await invoke<string>("local_device_name").catch(() => ""));
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
void boot();
