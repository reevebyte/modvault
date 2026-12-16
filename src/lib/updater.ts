import type { Update } from "@tauri-apps/plugin-updater";
import { GITHUB_REPO_URL, isGitHubReleaseConfigured } from "./appMeta";
import { openExternalUrl } from "./openExternal";

export interface AvailableUpdateInfo {
  version: string;
  currentVersion: string;
  date?: string;
  body?: string;
}

export type UpdateCheckState =
  | { status: "idle" }
  | { status: "checking" }
  | { status: "up-to-date"; checkedAt: number }
  | { status: "available"; info: AvailableUpdateInfo }
  | {
      status: "downloading";
      info: AvailableUpdateInfo;
      downloaded: number;
      total: number | null;
    }
  | { status: "installing"; info: AvailableUpdateInfo }
  | { status: "unconfigured" }
  | { status: "error"; message: string };

const isTauriEnv =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

let pendingUpdate: Update | null = null;

function toUpdateInfo(update: Update): AvailableUpdateInfo {
  return {
    version: update.version,
    currentVersion: update.currentVersion,
    date: update.date,
    body: update.body,
  };
}

export async function checkForAppUpdate(): Promise<UpdateCheckState> {
  if (!isGitHubReleaseConfigured()) {
    pendingUpdate = null;
    return { status: "unconfigured" };
  }
  if (!isTauriEnv) {
    pendingUpdate = null;
    return { status: "up-to-date", checkedAt: Date.now() };
  }
  const { check } = await import("@tauri-apps/plugin-updater");
  const update = await check();
  if (update) {
    pendingUpdate = update;
    return { status: "available", info: toUpdateInfo(update) };
  }
  pendingUpdate = null;
  return { status: "up-to-date", checkedAt: Date.now() };
}

export async function downloadAndInstallAppUpdate(
  onState: (next: UpdateCheckState) => void,
): Promise<boolean> {
  if (!isGitHubReleaseConfigured() || !isTauriEnv) {
    onState(
      isGitHubReleaseConfigured()
        ? { status: "up-to-date", checkedAt: Date.now() }
        : { status: "unconfigured" },
    );
    return false;
  }

  let update = pendingUpdate;
  if (!update) {
    const { check } = await import("@tauri-apps/plugin-updater");
    update = await check();
  }
  if (!update) {
    pendingUpdate = null;
    onState({ status: "up-to-date", checkedAt: Date.now() });
    return false;
  }

  const info = toUpdateInfo(update);
  let downloaded = 0;
  let total: number | null = null;

  await update.downloadAndInstall((event) => {
    if (event.event === "Started") {
      total = event.data.contentLength ?? null;
      downloaded = 0;
      onState({ status: "downloading", info, downloaded, total });
    } else if (event.event === "Progress") {
      downloaded += event.data.chunkLength;
      onState({ status: "downloading", info, downloaded, total });
    } else if (event.event === "Finished") {
      onState({ status: "installing", info });
    }
  });

  pendingUpdate = null;
  const { relaunch } = await import("@tauri-apps/plugin-process");
  await relaunch();
  return true;
}

export async function openGitHubHomepage(): Promise<void> {
  await openExternalUrl(GITHUB_REPO_URL);
}
