import { useSyncExternalStore } from "react";
import {
  checkForUpdate,
  hasNativeAppLifecycle,
  installUpdate,
  type AppUpdate,
} from "./native/appLifecycle";

export type UpdateSnapshot = {
  availableVersion: string | null;
  downloadedVersion: string | null;
  downloadedBytes: number;
  totalBytes: number | null;
  lastCheckedAt: number | null;
  checking: boolean;
  downloading: boolean;
  installing: boolean;
};

const LAST_CHECKED_KEY = "crbyok.update-last-checked";

function loadLastCheckedAt(): number | null {
  try {
    const raw = Number(localStorage.getItem(LAST_CHECKED_KEY));
    return Number.isFinite(raw) && raw > 0 ? raw : null;
  } catch {
    return null;
  }
}

function saveLastCheckedAt(timestamp: number) {
  try {
    localStorage.setItem(LAST_CHECKED_KEY, String(timestamp));
  } catch {
    // Keep in-memory timestamp when storage is unavailable.
  }
}

let snapshot: UpdateSnapshot = {
  availableVersion: null,
  downloadedVersion: null,
  downloadedBytes: 0,
  totalBytes: null,
  lastCheckedAt: loadLastCheckedAt(),
  checking: false,
  downloading: false,
  installing: false,
};
let availableUpdate: AppUpdate | null = null;
let pendingCheck: Promise<string | null> | null = null;
let pendingDownload: Promise<void> | null = null;
const listeners = new Set<() => void>();

function update(patch: Partial<UpdateSnapshot>) {
  snapshot = { ...snapshot, ...patch };
  listeners.forEach((listener) => listener());
}

async function replaceAvailableUpdate(next: AppUpdate | null) {
  const previous = availableUpdate;
  const sameDownloaded = Boolean(
    next && previous && next.version === previous.version && snapshot.downloadedVersion === next.version,
  );
  if (sameDownloaded) {
    if (next && next !== previous) await next.close();
    return;
  }
  availableUpdate = next;
  update({
    availableVersion: next?.version ?? null,
    downloadedVersion: null,
  });
  if (previous && previous !== next) await previous.close();
}

async function downloadCurrentUpdate(): Promise<void> {
  const current = availableUpdate;
  if (!current?.download || snapshot.downloadedVersion === current.version) return;
  if (pendingDownload) return pendingDownload;
  const targetVersion = current.version;
  update({ downloading: true, downloadedBytes: 0, totalBytes: null });
  pendingDownload = (async () => {
    await current.download!((downloadedBytes, totalBytes) => {
      if (availableUpdate === current) update({ downloadedBytes, totalBytes });
    });
    if (availableUpdate === current) {
      update({ downloadedVersion: targetVersion });
    }
  })();
  try {
    await pendingDownload;
  } finally {
    pendingDownload = null;
    update({ downloading: false });
  }
}

export const updateStore = {
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
  getSnapshot: () => snapshot,

  async check(options?: { autoDownload?: boolean }): Promise<string | null> {
    if (!hasNativeAppLifecycle()) return null;
    if (pendingCheck) return pendingCheck;
    update({ checking: true });
    pendingCheck = (async () => {
      const next = await checkForUpdate();
      const checkedAt = Date.now();
      saveLastCheckedAt(checkedAt);
      update({ lastCheckedAt: checkedAt });
      await replaceAvailableUpdate(next);
      return next?.version ?? null;
    })();
    let version: string | null = null;
    try {
      version = await pendingCheck;
    } finally {
      pendingCheck = null;
      update({ checking: false });
    }
    if (version && options?.autoDownload) {
      try {
        await downloadCurrentUpdate();
      } catch {
        // Leave availableVersion ready for manual download/install if background download fails.
      }
    }
    return version;
  },

  async install(): Promise<void> {
    const current = availableUpdate;
    if (!current) return;
    if (pendingDownload) {
      await pendingDownload.catch(() => {});
    }
    update({ installing: true, downloadedBytes: 0, totalBytes: null });
    try {
      await installUpdate(current, (downloadedBytes, totalBytes) => {
        if (availableUpdate === current) update({ downloadedBytes, totalBytes });
      });
    } finally {
      update({ installing: false });
    }
  },
};

export function useUpdateStore(): UpdateSnapshot {
  return useSyncExternalStore(updateStore.subscribe, updateStore.getSnapshot);
}
