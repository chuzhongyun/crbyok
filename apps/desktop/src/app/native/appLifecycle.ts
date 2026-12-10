import { getVersion } from "@tauri-apps/api/app";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type DownloadEvent, type Update } from "@tauri-apps/plugin-updater";
import { controlApi } from "../../api/client";
import type { DesktopSettings, DockIconMode } from "../../api/generated";
import { desktopPlatform } from "./platform";

export function hasNativeAppLifecycle(): boolean {
  return isTauri();
}

export function hasDockVisibilitySetting(): boolean {
  return hasNativeAppLifecycle() && desktopPlatform() === "macos";
}

export async function currentAppVersion(): Promise<string> {
  return hasNativeAppLifecycle() ? getVersion() : "dev";
}

export async function readAutostart(): Promise<boolean> {
  return isEnabled();
}

export async function writeAutostart(enabled: boolean): Promise<void> {
  await (enabled ? enable() : disable());
}

export async function readDesktopSettings(): Promise<DesktopSettings> {
  return controlApi.settingsDesktopGet();
}

export async function writeSilentStart(silentStart: boolean): Promise<void> {
  await controlApi.settingsDesktopUpdate({ silent_start: silentStart });
}

export async function writeDockIconMode(mode: DockIconMode): Promise<void> {
  await invoke("set_dock_icon_mode", { mode });
}

export type UpdateProgressHandler = (downloadedBytes: number, totalBytes: number | null) => void;

export type AppUpdate = {
  version: string;
  download?: (onProgress?: UpdateProgressHandler) => Promise<void>;
  install(onProgress?: UpdateProgressHandler): Promise<void>;
  close(): Promise<void>;
};

type PortableUpdateInfo = {
  version: string;
};

function trackDownload(onProgress?: UpdateProgressHandler): ((event: DownloadEvent) => void) | undefined {
  if (!onProgress) return undefined;
  let downloaded = 0;
  let total: number | null = null;
  return (event) => {
    if (event.event === "Started") {
      total = event.data.contentLength ?? null;
      onProgress(0, total);
    } else if (event.event === "Progress") {
      downloaded += event.data.chunkLength;
      onProgress(downloaded, total);
    } else if (event.event === "Finished") {
      onProgress(total ?? downloaded, total);
    }
  };
}

export async function checkForUpdate(): Promise<AppUpdate | null> {
  if (desktopPlatform() === "windows") {
    const update = await invoke<PortableUpdateInfo | null>("check_portable_update");
    if (!update) return null;
    return {
      version: update.version,
      install: () => invoke("install_portable_update", { expectedVersion: update.version }),
      close: async () => {},
    };
  }

  const update: Update | null = await check();
  if (!update) return null;
  let downloaded = false;
  return {
    version: update.version,
    download: async (onProgress) => {
      if (downloaded) return;
      await update.download(trackDownload(onProgress));
      downloaded = true;
    },
    install: async (onProgress) => {
      if (downloaded) {
        await update.install();
      } else {
        await update.downloadAndInstall(trackDownload(onProgress));
      }
      await relaunch();
    },
    close: () => update.close(),
  };
}

export async function installUpdate(update: AppUpdate, onProgress?: UpdateProgressHandler): Promise<void> {
  await update.install(onProgress);
}
