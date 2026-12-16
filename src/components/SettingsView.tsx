import { open } from "@tauri-apps/plugin-dialog";
import { motion } from "motion/react";
import {
  useEffect,
  useState,
  type MouseEvent,
  type ReactNode,
} from "react";
import { useShallow } from "zustand/react/shallow";
import { isGitHubReleaseConfigured } from "../lib/appMeta";
import { formatBytes, formatTimestamp } from "../lib/format";
import { api, extractErrorMessage } from "../lib/tauri";
import { openGitHubHomepage } from "../lib/updater";
import { cn } from "../lib/utils";
import {
  applyResolvedTheme,
  isThemeDark,
  normalizeThemeMode,
  resolveDaisyTheme,
  useAppStore,
  type SettingsSection,
  type ThemeMode,
} from "../store/useAppStore";
import type { AppSettings, SyncMode } from "../types/models";
import { AppIcon, type AppIconName } from "./motion/MorphToggleIcon";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Input } from "./ui/input";
import { SegmentedTabs } from "./ui/segmented-tabs";
import { triggerSkiperThemeTransition } from "./ui/skiper-ui/skiper26";
import { SpotlightCard } from "./ui/spotlight-card";
import { Switch } from "./ui/switch";
import { Tabs, TabsContent } from "./ui/tabs";

const SECTION_TABS: {
  id: SettingsSection;
  label: string;
  icon: AppIconName;
}[] = [
  { id: "general", label: "常规", icon: "settings" },
  { id: "storage", label: "存储", icon: "hard-drive" },
  { id: "sync", label: "同步", icon: "arrow-left-right" },
  { id: "about", label: "关于", icon: "info" },
];

const BACKUP_INTERVAL_PRESETS = [10, 15, 30, 60] as const;

const BACKUP_RETENTION_OPTIONS: { value: number; label: string }[] = [
  { value: 5, label: "5 份" },
  { value: 10, label: "10 份" },
  { value: 20, label: "20 份" },
  { value: 0, label: "不限" },
];

const SYNC_PATCH_LIMIT_OPTIONS: { value: number; label: string }[] = [
  { value: 100, label: "100 MB" },
  { value: 500, label: "500 MB" },
  { value: 1024, label: "1 GB" },
  { value: 2048, label: "2 GB" },
  { value: 0, label: "不限" },
];

const SYNC_MODE_OPTIONS: { value: SyncMode; label: string }[] = [
  { value: "webdav", label: "WebDAV 网盘" },
  { value: "local", label: "同步盘目录" },
];

const DEFAULT_SETTINGS_FORM: AppSettings = {
  patchRepoRoot: "",
  saveBackupRoot: "",
  steamPathOverride: "",
  theme: "modvault-light",
  autoStart: false,
  closeAction: "exit",
  afterLaunchAction: "keep",
  autoScanSteamOnStartup: false,
  autoBackupEnabled: false,
  autoBackupWhileRunning: true,
  autoBackupIntervalMinutes: 30,
  autoBackupOnGameExit: true,
  autoBackupMaxKeep: 10,
  autoCheckUpdates: true,
  syncVaultEnabled: false,
  syncVaultPath: "",
  syncDeviceId: "",
  syncDeviceName: "",
  syncPatchesEnabled: true,
  syncPatchMaxMb: 500,
  syncMode: "webdav",
  syncWebdavUrl: "",
  syncWebdavUsername: "",
  syncWebdavPassword: "",
};

function SettingsCard({
  title,
  extra,
  children,
}: {
  title: string;
  extra?: ReactNode;
  children: ReactNode;
}) {
  return (
    <SpotlightCard className="p-5">
      <div className="mb-3.5 flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-sm font-semibold text-foreground">{title}</h2>
        {extra}
      </div>
      <div className="divide-y divide-border/60">{children}</div>
    </SpotlightCard>
  );
}

function SettingRow({
  title,
  description,
  children,
  disabled,
}: {
  title: string;
  description?: ReactNode;
  children: ReactNode;
  disabled?: boolean;
}) {
  return (
    <div
      className={cn(
        "flex flex-wrap items-center justify-between gap-3 py-3 first:pt-0 last:pb-0 transition-opacity",
        disabled && "pointer-events-none opacity-50",
      )}
    >
      <div className="min-w-0 flex-1 space-y-0.5">
        <div className="text-xs font-medium text-foreground">{title}</div>
        {description && (
          <div className="text-[11px] leading-relaxed text-muted-foreground">
            {description}
          </div>
        )}
      </div>
      <div className="flex shrink-0 flex-wrap items-center gap-2">
        {children}
      </div>
    </div>
  );
}

function SegmentedChoice<T extends string | number>({
  value,
  options,
  disabled,
  onSelect,
}: {
  value: T;
  options: readonly { value: T; label: string }[];
  disabled?: boolean;
  onSelect: (val: T, e: MouseEvent<HTMLButtonElement>) => void;
}) {
  return (
    <div className="inline-flex items-center gap-0.5 rounded-lg border border-border/75 bg-muted/55 p-0.5">
      {options.map((opt) => {
        const selected = value === opt.value;
        return (
          <button
            key={String(opt.value)}
            type="button"
            disabled={disabled}
            onClick={(e) => onSelect(opt.value, e)}
            className={cn(
              "cursor-pointer rounded-md px-2.5 py-1 text-xs tabular-nums transition-colors disabled:cursor-not-allowed",
              selected
                ? "bg-card font-medium text-foreground shadow-2xs ring-1 ring-border/75"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}

export function SettingsView() {
  const {
    settings,
    storageStats,
    autoBackupStatus,
    syncReport,
    syncingVault,
    scanningSteam,
    settingsSection,
    updateState,
    setSettingsSection,
    saveSettings,
    refreshSettings,
    refreshGames,
    refreshStorageStats,
    refreshAutoBackupStatus,
    syncVaultNow,
    scanSteam,
    checkForUpdates,
    installAvailableUpdate,
    pushToast,
  } = useAppStore(
    useShallow((s) => ({
      settings: s.settings,
      storageStats: s.storageStats,
      autoBackupStatus: s.autoBackupStatus,
      syncReport: s.syncReport,
      syncingVault: s.syncingVault,
      scanningSteam: s.scanningSteam,
      settingsSection: s.settingsSection,
      updateState: s.updateState,
      setSettingsSection: s.setSettingsSection,
      saveSettings: s.saveSettings,
      refreshSettings: s.refreshSettings,
      refreshGames: s.refreshGames,
      refreshStorageStats: s.refreshStorageStats,
      refreshAutoBackupStatus: s.refreshAutoBackupStatus,
      syncVaultNow: s.syncVaultNow,
      scanSteam: s.scanSteam,
      checkForUpdates: s.checkForUpdates,
      installAvailableUpdate: s.installAvailableUpdate,
      pushToast: s.pushToast,
    })),
  );

  const [cleaningCache, setCleaningCache] = useState(false);
  const [deduplicatingLinks, setDeduplicatingLinks] = useState(false);
  const [includeSafetyBackups, setIncludeSafetyBackups] = useState(false);
  const [pendingMigrate, setPendingMigrate] = useState<{
    kind: "patch_repo" | "save_backup";
    oldRoot: string;
    newRoot: string;
  } | null>(null);
  const [migratingStorage, setMigratingStorage] = useState(false);

  const [form, setForm] = useState<AppSettings>(
    () => settings ?? DEFAULT_SETTINGS_FORM,
  );
  const [customIntervalInput, setCustomIntervalInput] = useState(() =>
    String(settings?.autoBackupIntervalMinutes ?? 30),
  );
  const [steamInput, setSteamInput] = useState(
    () => settings?.steamPathOverride ?? "",
  );
  const [deviceNameInput, setDeviceNameInput] = useState(
    () => settings?.syncDeviceName ?? "",
  );
  const [webdavUrlInput, setWebdavUrlInput] = useState(
    () => settings?.syncWebdavUrl ?? "",
  );
  const [webdavUserInput, setWebdavUserInput] = useState(
    () => settings?.syncWebdavUsername ?? "",
  );
  const [webdavPassInput, setWebdavPassInput] = useState(
    () => settings?.syncWebdavPassword ?? "",
  );
  const [showWebdavPass, setShowWebdavPass] = useState(false);
  const [testingWebdav, setTestingWebdav] = useState(false);
  const [webdavTestMessage, setWebdavTestMessage] = useState<string | null>(
    null,
  );

  useEffect(() => {
    if (settings) {
      setForm(settings);
      setCustomIntervalInput(String(settings.autoBackupIntervalMinutes));
      setSteamInput(settings.steamPathOverride);
      setDeviceNameInput(settings.syncDeviceName);
      setWebdavUrlInput(settings.syncWebdavUrl);
      setWebdavUserInput(settings.syncWebdavUsername);
      setWebdavPassInput(settings.syncWebdavPassword);
    }
  }, [settings]);

  useEffect(() => {
    if (settingsSection === "storage") {
      void refreshStorageStats();
      void refreshAutoBackupStatus();
    } else if (settingsSection === "about") {
      void refreshStorageStats();
    }
  }, [settingsSection, refreshStorageStats, refreshAutoBackupStatus]);

  const activeThemeMode = normalizeThemeMode(form.theme);
  const activeIsDark = isThemeDark(form.theme);

  const updateSettingImmediate = async (
    patch: Partial<AppSettings>,
    toastMessage?: string,
  ): Promise<boolean> => {
    const next = { ...form, ...patch };
    setForm(next);
    if (patch.autoBackupIntervalMinutes !== undefined) {
      setCustomIntervalInput(String(patch.autoBackupIntervalMinutes));
    }
    try {
      await saveSettings(next, true);
      if (toastMessage) {
        pushToast("success", toastMessage);
      }
      return true;
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
      if (settings) {
        setForm(settings);
        setCustomIntervalInput(String(settings.autoBackupIntervalMinutes));
      }
      return false;
    }
  };

  const commitCustomInterval = () => {
    const parsed = Number.parseInt(customIntervalInput.trim(), 10);
    if (Number.isNaN(parsed)) {
      setCustomIntervalInput(String(form.autoBackupIntervalMinutes));
      return;
    }
    const clamped = Math.min(1440, Math.max(1, parsed));
    setCustomIntervalInput(String(clamped));
    if (clamped !== form.autoBackupIntervalMinutes) {
      void updateSettingImmediate({ autoBackupIntervalMinutes: clamped });
    }
  };

  const commitSteamDir = () => {
    const clean = steamInput.trim();
    if (clean !== form.steamPathOverride) {
      void updateSettingImmediate(
        { steamPathOverride: clean },
        clean ? "已保存 Steam 根目录" : "已恢复自动检测 Steam 目录",
      );
    }
  };

  const handleChangeSteamDir = async () => {
    const picked = await open({
      directory: true,
      multiple: false,
      title: "选择 Steam 安装根目录",
    });
    if (typeof picked === "string" && picked.trim()) {
      const clean = picked.trim();
      setSteamInput(clean);
      await updateSettingImmediate(
        { steamPathOverride: clean },
        "已更新 Steam 根目录",
      );
    }
  };

  const handleResetSteamDir = async () => {
    setSteamInput("");
    await updateSettingImmediate(
      { steamPathOverride: "" },
      "已恢复自动检测 Steam 目录",
    );
  };

  const handleSelectThemeMode = (
    mode: ThemeMode,
    e: MouseEvent<HTMLButtonElement>,
  ) => {
    const updated = { ...form, theme: mode };
    const nextResolved = resolveDaisyTheme(mode);
    const curResolved = resolveDaisyTheme(form.theme);
    setForm(updated);
    if (nextResolved === curResolved) {
      void saveSettings(updated, true);
      return;
    }
    triggerSkiperThemeTransition(
      e,
      () => {
        applyResolvedTheme(mode);
        void saveSettings(updated, true);
      },
      "circle",
      "top-left",
    );
  };

  const handleChangeDirectory = async (
    field: "patchRepoRoot" | "saveBackupRoot",
    title: string,
  ) => {
    const picked = await open({ directory: true, multiple: false, title });
    if (typeof picked !== "string" || !picked.trim()) return;
    const clean = picked.trim();
    const norm = (p: string) =>
      p.trim().replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
    if (norm(clean) === norm(form[field])) return;
    setPendingMigrate({
      kind: field === "patchRepoRoot" ? "patch_repo" : "save_backup",
      oldRoot: form[field],
      newRoot: clean,
    });
  };

  const executeStorageMigration = async (moveExisting: boolean) => {
    if (!pendingMigrate || migratingStorage) return;
    setMigratingStorage(true);
    try {
      const res = await api.migrateStorageRoot(
        pendingMigrate.kind,
        pendingMigrate.newRoot,
        moveExisting,
      );
      await Promise.all([
        refreshSettings(),
        refreshStorageStats(),
        refreshGames(),
      ]);
      setPendingMigrate(null);
      if (moveExisting && res.movedFiles > 0) {
        pushToast(
          "success",
          `已迁移 ${res.movedFiles} 个文件（${formatBytes(res.movedBytes)}）并更新路径`,
        );
      } else {
        pushToast("success", "已更新存储目录");
      }
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setMigratingStorage(false);
    }
  };

  const handleOpenDir = async (dirPath: string) => {
    if (!dirPath.trim()) return;
    try {
      await api.openInExplorer(dirPath.trim(), false);
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    }
  };

  const handleCleanupStorage = async () => {
    if (cleaningCache) return;
    setCleaningCache(true);
    try {
      const res = await api.cleanupTempCache(includeSafetyBackups);
      await refreshStorageStats();
      if (res.removedEntries > 0 || res.freedBytes > 0) {
        pushToast(
          "success",
          `已清理 ${res.removedEntries} 项残留并压缩数据库（释放 ${formatBytes(res.freedBytes)}）`,
        );
      } else {
        pushToast("info", "当前存储空间很干净，已完成数据库压缩优化");
      }
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setCleaningCache(false);
    }
  };

  const handleDeduplicateHardlinks = async () => {
    if (deduplicatingLinks) return;
    setDeduplicatingLinks(true);
    try {
      const res = await api.deduplicateRepoHardlinks();
      await refreshStorageStats();
      if (res.linkedFiles > 0) {
        pushToast(
          "success",
          `已建立 ${res.linkedFiles} 个同盘硬链接（节省 ${formatBytes(res.freedBytes)} 实际空间）`,
        );
      } else if (res.alreadyLinked > 0) {
        pushToast(
          "info",
          `所有同盘文件（${res.alreadyLinked} 个）已处于硬链接共享状态`,
        );
      } else {
        pushToast("info", "暂无可同盘硬链接的重复补丁文件");
      }
    } catch (err) {
      pushToast("error", extractErrorMessage(err));
    } finally {
      setDeduplicatingLinks(false);
    }
  };

  const commitDeviceName = () => {
    const clean = deviceNameInput.trim();
    if (!clean) {
      setDeviceNameInput(form.syncDeviceName);
      return;
    }
    if (clean !== form.syncDeviceName) {
      void updateSettingImmediate({ syncDeviceName: clean }, "已更新设备名称");
    }
  };

  const commitWebdavConfig = async (showSavedToast = false): Promise<boolean> => {
    const nextUrl = webdavUrlInput.trim();
    const nextUser = webdavUserInput.trim();
    const nextPass = webdavPassInput;
    if (
      nextUrl === form.syncWebdavUrl &&
      nextUser === form.syncWebdavUsername &&
      nextPass === form.syncWebdavPassword
    ) {
      if (showSavedToast) {
        pushToast("info", "WebDAV 配置未变更");
      }
      return true;
    }
    return updateSettingImmediate(
      {
        syncWebdavUrl: nextUrl,
        syncWebdavUsername: nextUser,
        syncWebdavPassword: nextPass,
      },
      showSavedToast ? "已保存 WebDAV 配置" : undefined,
    );
  };

  const handleToggleSyncEnabled = async (enabled: boolean) => {
    const saved = await updateSettingImmediate(
      { syncVaultEnabled: enabled },
      enabled ? "已开启跨设备同步" : "已关闭跨设备同步",
    );
    if (!saved || !enabled) return;
    const configured =
      form.syncMode === "webdav"
        ? Boolean(webdavUrlInput.trim() || form.syncWebdavUrl.trim())
        : Boolean(form.syncVaultPath.trim());
    if (configured) {
      void syncVaultNow(undefined, false);
    }
  };

  const handleTestWebdav = async () => {
    if (testingWebdav) return;
    setTestingWebdav(true);
    setWebdavTestMessage(null);
    try {
      const saved = await commitWebdavConfig(false);
      if (!saved) return;
      const msg = await api.testWebdavConnection(
        webdavUrlInput.trim(),
        webdavUserInput.trim(),
        webdavPassInput,
      );
      setWebdavTestMessage(msg);
      pushToast("success", msg);
    } catch (err) {
      const msg = extractErrorMessage(err);
      setWebdavTestMessage(msg);
      pushToast("error", msg);
    } finally {
      setTestingWebdav(false);
    }
  };

  const handleSyncNow = async () => {
    if (form.syncMode === "webdav") {
      const saved = await commitWebdavConfig(false);
      if (!saved) return;
    }
    void syncVaultNow(undefined, false);
  };

  const handlePickSyncVaultDir = async () => {
    const picked = await open({
      directory: true,
      multiple: false,
      title: "选择跨设备同步文件夹（OneDrive / 坚果云 / NAS 等）",
    });
    if (typeof picked !== "string" || !picked.trim()) return;
    const ok = await updateSettingImmediate(
      { syncVaultPath: picked.trim(), syncVaultEnabled: true },
      "已设置跨设备同步目录",
    );
    if (ok) {
      void syncVaultNow(undefined, false);
    }
  };

  const storageSegments = (() => {
    if (!storageStats || storageStats.totalBytes <= 0) return [];
    const total = storageStats.totalBytes;
    const raw = [
      {
        key: "patches",
        label: "Mod / 补丁",
        bytes: storageStats.patchesBytes,
        colorClass: "bg-foreground/85",
      },
      {
        key: "originals",
        label: "原版备份",
        bytes: storageStats.originalsBytes,
        colorClass: "bg-foreground/50",
      },
      {
        key: "snapshots",
        label: "存档快照",
        bytes: storageStats.saveSnapshotsBytes,
        colorClass: "bg-success/80",
      },
      {
        key: "safety",
        label: "回滚安全备份",
        bytes: storageStats.saveSafetyBytes,
        colorClass: "bg-warning/80",
      },
      {
        key: "meta",
        label: "封面与数据库",
        bytes: storageStats.coversBytes + storageStats.databaseBytes,
        colorClass: "bg-info/75",
      },
      {
        key: "temp",
        label: "临时缓存",
        bytes: storageStats.tempCacheBytes,
        colorClass: "bg-error/75",
      },
    ];
    return raw.map((seg) => ({
      ...seg,
      pct: Math.max(seg.bytes > 0 ? 1.5 : 0, (seg.bytes / total) * 100),
    }));
  })();

  const isSyncTargetConfigured =
    form.syncMode === "webdav"
      ? Boolean(webdavUrlInput.trim() || form.syncWebdavUrl.trim())
      : Boolean(form.syncVaultPath.trim());

  return (
    <div className="mx-auto max-w-3xl px-6 pt-2 pb-8">
      <Tabs
        value={settingsSection}
        onValueChange={(v) => setSettingsSection(v as SettingsSection)}
        className="gap-4"
      >
        <div className="sticky top-0 z-20 -mx-2 border-b border-border/40 bg-background/95 px-2 py-2.5">
          <SegmentedTabs
            items={SECTION_TABS}
            value={settingsSection}
            onValueChange={setSettingsSection}
            layoutId="settings-section-pill"
          />
        </div>

        {/* 1. 常规 */}
        <TabsContent value="general">
          <motion.div
            key="general-panel"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            transition={{ duration: 0.12, ease: "easeOut" }}
            className="space-y-4"
          >
            <SettingsCard title="外观与窗口">
              <SettingRow title="主题模式" description="切换浅色、深色或跟随系统主题">
                <SegmentedChoice
                  value={activeThemeMode}
                  options={[
                    { value: "light", label: "浅色" },
                    { value: "dark", label: "深色" },
                    { value: "system", label: "跟随系统" },
                  ]}
                  onSelect={(val, e) => handleSelectThemeMode(val, e)}
                />
              </SettingRow>

              <SettingRow
                title="关闭主窗口时"
                description="最小化到托盘后可在后台持续执行退出自动备份"
              >
                <SegmentedChoice
                  value={form.closeAction}
                  options={[
                    { value: "exit", label: "直接退出" },
                    { value: "minimize_to_tray", label: "最小化到托盘" },
                  ]}
                  onSelect={(val) =>
                    void updateSettingImmediate({ closeAction: val })
                  }
                />
              </SettingRow>

              <SettingRow title="启动游戏后">
                <SegmentedChoice
                  value={form.afterLaunchAction}
                  options={[
                    { value: "keep", label: "保持窗口" },
                    { value: "minimize", label: "最小化窗口" },
                  ]}
                  onSelect={(val) =>
                    void updateSettingImmediate({ afterLaunchAction: val })
                  }
                />
              </SettingRow>

              <SettingRow title="开机自动启动">
                <Switch
                  aria-label="开机自动启动"
                  checked={form.autoStart}
                  onCheckedChange={(v) =>
                    void updateSettingImmediate({ autoStart: v })
                  }
                />
              </SettingRow>

              <SettingRow
                title="启动时自动扫描 Steam 游戏库"
                description="在后台比对新安装或已卸载的游戏目录"
              >
                <Switch
                  aria-label="启动时自动扫描 Steam"
                  checked={form.autoScanSteamOnStartup}
                  onCheckedChange={(v) =>
                    void updateSettingImmediate({
                      autoScanSteamOnStartup: v,
                    })
                  }
                />
              </SettingRow>
            </SettingsCard>

            <SettingsCard
              title="Steam 目录"
              extra={
                <Button
                  type="button"
                  variant="outline"
                  size="xs"
                  disabled={scanningSteam}
                  onClick={() => void scanSteam()}
                >
                  <AppIcon
                    name="refresh-cw"
                    size={12}
                    className={scanningSteam ? "animate-spin" : ""}
                  />
                  {scanningSteam ? "扫描中..." : "立即扫描 Steam"}
                </Button>
              }
            >
              <div className="space-y-2.5 pt-0.5">
                <div className="text-[11px] text-muted-foreground">
                  留空时自动从 Windows 注册表与常见路径探测，如需指定自定义库根目录可在此填写或浏览选择。
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <Input
                    value={steamInput}
                    onChange={(e) => setSteamInput(e.target.value)}
                    onBlur={commitSteamDir}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        commitSteamDir();
                      }
                    }}
                    placeholder="自动检测（例如 C:\Program Files (x86)\Steam）"
                    className="h-8 min-w-[220px] flex-1 font-mono text-xs"
                  />
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => void handleChangeSteamDir()}
                  >
                    <AppIcon name="folder-open" size={13} />
                    浏览
                  </Button>
                  {form.steamPathOverride.trim() && (
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      onClick={() => void handleResetSteamDir()}
                    >
                      恢复自动
                    </Button>
                  )}
                </div>
              </div>
            </SettingsCard>
          </motion.div>
        </TabsContent>

        {/* 2. 存储 */}
        <TabsContent value="storage">
          <motion.div
            key="storage-panel"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            transition={{ duration: 0.12, ease: "easeOut" }}
            className="space-y-4"
          >
            <SettingsCard
              title="存储空间概览"
              extra={
                <div className="flex items-center gap-3">
                  <span className="text-xs text-muted-foreground">
                    总占用{" "}
                    <strong className="font-semibold tabular-nums text-foreground">
                      {storageStats ? formatBytes(storageStats.totalBytes) : "计算中..."}
                    </strong>
                  </span>
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    onClick={() => void refreshStorageStats()}
                  >
                    <AppIcon name="refresh-cw" size={12} />
                    刷新
                  </Button>
                </div>
              }
            >
              <div className="space-y-3.5 pt-0.5">
                <div className="flex h-2.5 w-full overflow-hidden rounded-full bg-muted">
                  {storageSegments.map((seg) =>
                    seg.bytes > 0 ? (
                      <div
                        key={seg.key}
                        title={`${seg.label}: ${formatBytes(seg.bytes)}`}
                        style={{ width: `${seg.pct}%` }}
                        className={cn(
                          "h-full transition-all duration-300",
                          seg.colorClass,
                        )}
                      />
                    ) : null,
                  )}
                </div>

                <div className="grid grid-cols-2 gap-x-6 gap-y-2 text-xs sm:grid-cols-3">
                  {[
                    {
                      label: "Mod / 补丁仓库",
                      bytes: storageStats?.patchesBytes ?? 0,
                      colorClass: "bg-foreground/85",
                    },
                    {
                      label: "原版文件备份",
                      bytes: storageStats?.originalsBytes ?? 0,
                      colorClass: "bg-foreground/50",
                    },
                    {
                      label: "存档快照",
                      bytes: storageStats?.saveSnapshotsBytes ?? 0,
                      colorClass: "bg-success/80",
                    },
                    {
                      label: "回滚安全备份",
                      bytes: storageStats?.saveSafetyBytes ?? 0,
                      colorClass: "bg-warning/80",
                    },
                    {
                      label: "封面与数据库",
                      bytes:
                        (storageStats?.coversBytes ?? 0) +
                        (storageStats?.databaseBytes ?? 0),
                      colorClass: "bg-info/75",
                    },
                    {
                      label: "临时缓存",
                      bytes: storageStats?.tempCacheBytes ?? 0,
                      colorClass: "bg-error/75",
                    },
                  ].map((item) => (
                    <div
                      key={item.label}
                      className="flex items-center justify-between gap-2"
                    >
                      <span className="flex items-center gap-1.5 text-muted-foreground">
                        <span
                          className={cn("h-2 w-2 shrink-0 rounded-[2px]", item.colorClass)}
                        />
                        {item.label}
                      </span>
                      <strong className="font-medium tabular-nums text-foreground">
                        {storageStats ? formatBytes(item.bytes) : "—"}
                      </strong>
                    </div>
                  ))}
                </div>

                {storageStats?.crossVolumeRepoWarning &&
                  storageStats.recommendedRepoDrive && (
                    <div className="alert alert-warning alert-soft text-xs">
                      <AppIcon
                        name="alert-triangle"
                        size={15}
                        className="shrink-0"
                      />
                      <span className="min-w-0 flex-1">
                        当前补丁仓库与多数游戏不在同一磁盘，启用大补丁时会额外复制占用空间。建议迁移至{" "}
                        <strong className="font-semibold">
                          {storageStats.recommendedRepoDrive}
                        </strong>{" "}
                        以启用同盘 NTFS 硬链接秒开与零重复占用。
                      </span>
                      <Button
                        type="button"
                        variant="outline"
                        size="xs"
                        onClick={() =>
                          void handleChangeDirectory(
                            "patchRepoRoot",
                            "选择 Mod 与补丁仓库位置",
                          )
                        }
                      >
                        迁移至 {storageStats.recommendedRepoDrive}
                      </Button>
                    </div>
                  )}
              </div>
            </SettingsCard>

            <SettingsCard title="数据目录与迁移">
              <SettingRow
                title="Mod / 补丁仓库目录"
                description={
                  <span
                    title={form.patchRepoRoot}
                    className="block max-w-md truncate font-mono"
                  >
                    {form.patchRepoRoot || "—"}
                  </span>
                }
              >
                <Button
                  type="button"
                  variant="outline"
                  size="xs"
                  onClick={() =>
                    void handleChangeDirectory(
                      "patchRepoRoot",
                      "选择 Mod 与补丁仓库位置",
                    )
                  }
                >
                  更改目录
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  aria-label="打开 Mod 与补丁仓库目录"
                  onClick={() => void handleOpenDir(form.patchRepoRoot)}
                >
                  <AppIcon name="folder-open" size={14} />
                </Button>
              </SettingRow>

              <SettingRow
                title="存档备份目录"
                description={
                  <span
                    title={form.saveBackupRoot}
                    className="block max-w-md truncate font-mono"
                  >
                    {form.saveBackupRoot || "—"}
                  </span>
                }
              >
                <Button
                  type="button"
                  variant="outline"
                  size="xs"
                  onClick={() =>
                    void handleChangeDirectory(
                      "saveBackupRoot",
                      "选择存档备份目录位置",
                    )
                  }
                >
                  更改目录
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  aria-label="打开存档备份目录"
                  onClick={() => void handleOpenDir(form.saveBackupRoot)}
                >
                  <AppIcon name="folder-open" size={14} />
                </Button>
              </SettingRow>
            </SettingsCard>

            <SettingsCard
              title="自动备份策略"
              extra={
                autoBackupStatus && (
                  <span className="text-[11px] text-muted-foreground">
                    {autoBackupStatus.active
                      ? autoBackupStatus.monitoredRunningCount > 0
                        ? `正在监控 ${autoBackupStatus.monitoredRunningCount} 款运行中游戏`
                        : "已开启监控，等待游戏启动"
                      : "未启用自动备份"}
                  </span>
                )
              }
            >
              <SettingRow
                title="启用自动存档备份"
                description="在后台监测游戏运行与退出并仅在存档变化时生成去重快照"
              >
                <Switch
                  aria-label="启用自动存档备份"
                  checked={form.autoBackupEnabled}
                  onCheckedChange={(v) =>
                    void updateSettingImmediate({ autoBackupEnabled: v })
                  }
                />
              </SettingRow>

              <SettingRow
                title="运行期间定时备份"
                disabled={!form.autoBackupEnabled}
              >
                <Switch
                  aria-label="运行期间定时备份"
                  disabled={!form.autoBackupEnabled}
                  checked={form.autoBackupWhileRunning}
                  onCheckedChange={(v) =>
                    void updateSettingImmediate({
                      autoBackupWhileRunning: v,
                    })
                  }
                />
              </SettingRow>

              <SettingRow
                title="定时备份间隔"
                disabled={
                  !form.autoBackupEnabled || !form.autoBackupWhileRunning
                }
              >
                <SegmentedChoice
                  value={form.autoBackupIntervalMinutes}
                  options={BACKUP_INTERVAL_PRESETS.map((m) => ({
                    value: m,
                    label: `${m} 分钟`,
                  }))}
                  disabled={
                    !form.autoBackupEnabled || !form.autoBackupWhileRunning
                  }
                  onSelect={(m) =>
                    void updateSettingImmediate({
                      autoBackupIntervalMinutes: m,
                    })
                  }
                />
                <div className="flex items-center gap-1.5">
                  <Input
                    type="number"
                    aria-label="自定义备份间隔分钟数"
                    min={1}
                    max={1440}
                    disabled={
                      !form.autoBackupEnabled || !form.autoBackupWhileRunning
                    }
                    value={customIntervalInput}
                    onChange={(e) => setCustomIntervalInput(e.target.value)}
                    onBlur={commitCustomInterval}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        commitCustomInterval();
                      }
                    }}
                    className="h-7 w-16 px-2 text-center text-xs tabular-nums"
                  />
                  <span className="text-xs text-muted-foreground">分钟</span>
                </div>
              </SettingRow>

              <SettingRow
                title="游戏退出时自动备份"
                disabled={!form.autoBackupEnabled}
              >
                <Switch
                  aria-label="游戏退出时自动备份"
                  disabled={!form.autoBackupEnabled}
                  checked={form.autoBackupOnGameExit}
                  onCheckedChange={(v) =>
                    void updateSettingImmediate({
                      autoBackupOnGameExit: v,
                    })
                  }
                />
              </SettingRow>

              <SettingRow
                title="单款保留自动快照上限"
                disabled={!form.autoBackupEnabled}
              >
                <SegmentedChoice
                  value={form.autoBackupMaxKeep}
                  options={BACKUP_RETENTION_OPTIONS}
                  disabled={!form.autoBackupEnabled}
                  onSelect={(val) =>
                    void updateSettingImmediate({ autoBackupMaxKeep: val })
                  }
                />
              </SettingRow>
            </SettingsCard>

            <SettingsCard title="空间清理与维护">
              <div className="space-y-3 pt-0.5">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="space-y-0.5">
                    <div className="text-xs font-medium text-foreground">
                      清理临时缓存、孤儿文件并压缩数据库
                    </div>
                    <div className="text-[11px] text-muted-foreground">
                      清理安装捕获镜像、孤立原版备份与未引用封面，并执行 SQLite VACUUM 释放空闲页。
                    </div>
                  </div>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={cleaningCache}
                    onClick={() => void handleCleanupStorage()}
                  >
                    <AppIcon name="trash-2" size={13} />
                    {cleaningCache ? "清理压缩中..." : "立即清理并优化"}
                  </Button>
                </div>

                <label className="flex cursor-pointer items-center justify-between gap-3 rounded-lg border border-border/70 bg-secondary/25 px-3 py-2 text-xs">
                  <span className="text-muted-foreground">
                    同时清理还原前的历史安全回滚备份（_pre_restore）
                    {storageStats && storageStats.saveSafetyBytes > 0 && (
                      <strong className="ml-2 font-medium tabular-nums text-foreground">
                        可额外释放 {formatBytes(storageStats.saveSafetyBytes)}
                      </strong>
                    )}
                  </span>
                  <input
                    type="checkbox"
                    className="checkbox checkbox-xs"
                    checked={includeSafetyBackups}
                    onChange={(e) => setIncludeSafetyBackups(e.target.checked)}
                  />
                </label>

                <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border/60 pt-3">
                  <div className="space-y-0.5">
                    <div className="text-xs font-medium text-foreground">
                      同盘硬链接去重
                    </div>
                    <div className="text-[11px] text-muted-foreground">
                      将仓库迁移后已部署在同一磁盘的大体积补丁改为 NTFS 硬链接，与游戏目录共享同一份数据块。
                    </div>
                  </div>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={deduplicatingLinks}
                    onClick={() => void handleDeduplicateHardlinks()}
                  >
                    <AppIcon name="arrow-left-right" size={13} />
                    {deduplicatingLinks ? "去重中..." : "执行去重"}
                  </Button>
                </div>
              </div>
            </SettingsCard>
          </motion.div>
        </TabsContent>

        {/* 3. 同步 */}
        <TabsContent value="sync">
          <motion.div
            key="sync-panel"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            transition={{ duration: 0.12, ease: "easeOut" }}
            className="space-y-4"
          >
            <SettingsCard title="跨设备同步与策略">
              <SettingRow
                title="启用跨设备同步"
                description="在多台设备间同步游戏存档快照、补丁包与启用方案"
              >
                <Switch
                  aria-label="启用跨设备同步"
                  checked={form.syncVaultEnabled}
                  onCheckedChange={(v) => void handleToggleSyncEnabled(v)}
                />
              </SettingRow>

              <SettingRow
                title="同步传输模式"
                description="支持标准 WebDAV 网盘直连或本地同步盘映射目录"
              >
                <SegmentedChoice
                  value={form.syncMode}
                  options={SYNC_MODE_OPTIONS}
                  onSelect={(val) =>
                    void updateSettingImmediate({ syncMode: val })
                  }
                />
              </SettingRow>

              <SettingRow
                title="本机设备名称"
                description="用于在多台设备同步时标识档案来源"
              >
                <div className="flex items-center gap-1.5">
                  <Input
                    value={deviceNameInput}
                    onChange={(e) => setDeviceNameInput(e.target.value)}
                    onBlur={commitDeviceName}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        commitDeviceName();
                      }
                    }}
                    placeholder="例如：台式机 / SteamDeck"
                    className="h-8 w-44 text-xs"
                  />
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={commitDeviceName}
                  >
                    <AppIcon name="save" size={12} />
                    保存
                  </Button>
                </div>
              </SettingRow>

              <SettingRow
                title="同时同步 Mod 与补丁包"
                description="关闭后仅同步存档快照与启用清单，节省云端空间"
                disabled={!form.syncVaultEnabled}
              >
                <Switch
                  aria-label="同时同步 Mod 与补丁包"
                  disabled={!form.syncVaultEnabled}
                  checked={form.syncPatchesEnabled}
                  onCheckedChange={(v) =>
                    void updateSettingImmediate({ syncPatchesEnabled: v })
                  }
                />
              </SettingRow>

              <SettingRow
                title="单个补丁同步体积上限"
                disabled={!form.syncVaultEnabled || !form.syncPatchesEnabled}
              >
                <SegmentedChoice
                  value={form.syncPatchMaxMb}
                  options={SYNC_PATCH_LIMIT_OPTIONS}
                  disabled={!form.syncVaultEnabled || !form.syncPatchesEnabled}
                  onSelect={(val) =>
                    void updateSettingImmediate({ syncPatchMaxMb: val })
                  }
                />
              </SettingRow>
            </SettingsCard>

            <SettingsCard
              title={form.syncMode === "webdav" ? "WebDAV 服务器配置" : "同步盘目录配置"}
              extra={
                syncReport && (
                  <div className="flex flex-wrap items-center gap-x-4 text-[11px] text-muted-foreground tabular-nums">
                    <span>最近同步 {formatTimestamp(syncReport.syncedAt)}</span>
                    <span>
                      上传 {syncReport.pushedSaves} 档 /{" "}
                      {syncReport.pushedPatches} 补丁
                    </span>
                    <span>
                      拉取 {syncReport.pulledSaves} 档 /{" "}
                      {syncReport.pulledPatches} 补丁
                    </span>
                  </div>
                )
              }
            >
              {form.syncMode === "webdav" ? (
                <div className="space-y-4 pt-0.5">
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                    <div className="space-y-1.5 sm:col-span-2">
                      <label className="block text-xs font-medium text-foreground">
                        服务器地址
                      </label>
                      <Input
                        value={webdavUrlInput}
                        onChange={(e) => setWebdavUrlInput(e.target.value)}
                        placeholder="https://dav.jianguoyun.com/dav/ModVault"
                        className="h-8 font-mono text-xs"
                      />
                    </div>

                    <div className="space-y-1.5">
                      <label className="block text-xs font-medium text-foreground">
                        用户名 / 账号
                      </label>
                      <Input
                        value={webdavUserInput}
                        onChange={(e) => setWebdavUserInput(e.target.value)}
                        placeholder="输入 WebDAV 账号"
                        className="h-8 text-xs"
                      />
                    </div>

                    <div className="space-y-1.5">
                      <label className="block text-xs font-medium text-foreground">
                        应用密码 / 授权码
                      </label>
                      <div className="flex items-center gap-1.5">
                        <Input
                          type={showWebdavPass ? "text" : "password"}
                          value={webdavPassInput}
                          onChange={(e) => setWebdavPassInput(e.target.value)}
                          placeholder="留空则保留本机已加密凭据"
                          className="h-8 flex-1 text-xs"
                        />
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          onClick={() => setShowWebdavPass((prev) => !prev)}
                          className="h-8 shrink-0 px-2.5 text-[11px]"
                        >
                          {showWebdavPass ? "隐藏" : "显示"}
                        </Button>
                      </div>
                    </div>
                  </div>

                  {webdavTestMessage && (
                    <div className="rounded-lg border border-border/75 bg-secondary/30 px-3 py-2 text-xs text-foreground">
                      {webdavTestMessage}
                    </div>
                  )}

                  {syncReport?.warnings && syncReport.warnings.length > 0 && (
                    <div className="alert alert-warning alert-soft text-xs">
                      <AppIcon
                        name="alert-triangle"
                        size={14}
                        className="shrink-0"
                      />
                      <div className="space-y-0.5">
                        {syncReport.warnings.map((w, idx) => (
                          <div key={idx}>{w}</div>
                        ))}
                      </div>
                    </div>
                  )}

                  <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border/60 pt-3">
                    <span className="text-[11px] text-muted-foreground">
                      密码使用 Windows DPAPI 本机加密存储，不会写入明文配置。
                    </span>
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={testingWebdav || !webdavUrlInput.trim()}
                        onClick={() => void handleTestWebdav()}
                      >
                        {testingWebdav ? "测试中..." : "测试连接"}
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => void commitWebdavConfig(true)}
                      >
                        保存配置
                      </Button>
                      <Button
                        type="button"
                        variant="default"
                        size="sm"
                        disabled={
                          syncingVault ||
                          !form.syncVaultEnabled ||
                          !isSyncTargetConfigured
                        }
                        onClick={() => void handleSyncNow()}
                      >
                        <AppIcon
                          name="refresh-cw"
                          size={13}
                          className={syncingVault ? "animate-spin" : ""}
                        />
                        {syncingVault ? "同步中..." : "立即同步"}
                      </Button>
                    </div>
                  </div>
                </div>
              ) : (
                <div className="space-y-3 pt-0.5">
                  <SettingRow
                    title="本地同步文件夹"
                    description={
                      <span
                        title={form.syncVaultPath || "尚未设置"}
                        className="block max-w-md truncate font-mono"
                      >
                        {form.syncVaultPath || "尚未设置同步文件夹"}
                      </span>
                    }
                  >
                    <Button
                      type="button"
                      variant="outline"
                      size="xs"
                      onClick={() => void handlePickSyncVaultDir()}
                    >
                      选择目录
                    </Button>
                    {form.syncVaultPath.trim() && (
                      <Button
                        type="button"
                        variant="ghost"
                        size="xs"
                        aria-label="打开同步目录"
                        onClick={() => void handleOpenDir(form.syncVaultPath)}
                      >
                        <AppIcon name="folder-open" size={14} />
                      </Button>
                    )}
                    <Button
                      type="button"
                      variant="default"
                      size="xs"
                      disabled={
                        syncingVault ||
                        !form.syncVaultEnabled ||
                        !isSyncTargetConfigured
                      }
                      onClick={() => void handleSyncNow()}
                    >
                      <AppIcon
                        name="refresh-cw"
                        size={12}
                        className={syncingVault ? "animate-spin" : ""}
                      />
                      {syncingVault ? "同步中..." : "立即同步"}
                    </Button>
                  </SettingRow>

                  {syncReport?.warnings && syncReport.warnings.length > 0 && (
                    <div className="alert alert-warning alert-soft text-xs">
                      <AppIcon
                        name="alert-triangle"
                        size={14}
                        className="shrink-0"
                      />
                      <div className="space-y-0.5">
                        {syncReport.warnings.map((w, idx) => (
                          <div key={idx}>{w}</div>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              )}
            </SettingsCard>
          </motion.div>
        </TabsContent>

        {/* 4. 关于 */}
        <TabsContent value="about">
          <motion.div
            key="about-panel"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            transition={{ duration: 0.12, ease: "easeOut" }}
            className="space-y-5 pt-2"
          >
            {(() => {
              const checkingUpdate = updateState.status === "checking";
              const downloadingUpdate = updateState.status === "downloading";
              const installingUpdate = updateState.status === "installing";
              const downloadPct =
                downloadingUpdate && updateState.total
                  ? Math.min(
                      100,
                      Math.round(
                        (updateState.downloaded / updateState.total) * 100,
                      ),
                    )
                  : null;

              return (
                <div className="flex flex-col items-center px-4 py-4 text-center">
                  <img
                    src={activeIsDark ? "/app-icon-light.png" : "/app-icon.png"}
                    alt="ModVault"
                    className="size-16 object-contain"
                  />
                  <h2 className="mt-3 text-lg font-semibold tracking-tight text-foreground">
                    ModVault
                  </h2>
                  <p className="mt-1 text-xs text-muted-foreground">
                    游戏 Mod、补丁与本地存档管理工具
                  </p>
                  <Badge
                    variant="secondary"
                    className="mt-2.5 rounded-full px-3 py-0.5 font-mono text-xs"
                  >
                    v{storageStats?.appVersion || "0.1.0"}
                  </Badge>

                  <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
                    {updateState.status === "available" ? (
                      <>
                        <Button
                          type="button"
                          variant="default"
                          size="sm"
                          className="rounded-full px-4"
                          onClick={() => void installAvailableUpdate()}
                        >
                          <AppIcon name="refresh-cw" size={14} />
                          立即更新到 v{updateState.info.version}
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="sm"
                          className="rounded-full px-3"
                          onClick={() => void checkForUpdates(false)}
                        >
                          重新检查
                        </Button>
                      </>
                    ) : downloadingUpdate || installingUpdate ? (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled
                        className="rounded-full px-4 tabular-nums"
                      >
                        <AppIcon
                          name="refresh-cw"
                          size={14}
                          className="animate-spin"
                        />
                        {installingUpdate
                          ? "正在安装更新..."
                          : downloadPct !== null
                            ? `下载中 ${downloadPct}%`
                            : "下载更新中..."}
                      </Button>
                    ) : (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={checkingUpdate}
                        onClick={() => void checkForUpdates(false)}
                        className="rounded-full px-4"
                      >
                        <AppIcon
                          name="refresh-cw"
                          size={14}
                          className={checkingUpdate ? "animate-spin" : ""}
                        />
                        {checkingUpdate ? "检查中..." : "检查更新"}
                      </Button>
                    )}
                  </div>

                  {downloadingUpdate && (
                    <div className="mt-3 w-56 space-y-1">
                      <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                        <div
                          className="h-full rounded-full bg-accent transition-all duration-150"
                          style={{ width: `${downloadPct ?? 35}%` }}
                        />
                      </div>
                      {updateState.total ? (
                        <div className="text-[11px] tabular-nums text-muted-foreground">
                          {formatBytes(updateState.downloaded)} /{" "}
                          {formatBytes(updateState.total)}
                        </div>
                      ) : null}
                    </div>
                  )}

                  {updateState.status === "up-to-date" && (
                    <p className="mt-2.5 flex items-center justify-center gap-1.5 text-xs text-muted-foreground">
                      <AppIcon
                        name="check-circle-2"
                        size={13}
                        className="text-accent"
                      />
                      <span>当前已是最新版本</span>
                    </p>
                  )}

                  {updateState.status === "unconfigured" && (
                    <p className="mt-2.5 text-xs text-muted-foreground">
                      待配置 GitHub 仓库与签名公钥后启用自动更新
                    </p>
                  )}

                  {updateState.status === "error" && (
                    <p className="mt-2.5 max-w-md text-xs text-destructive">
                      {updateState.message}
                    </p>
                  )}

                  {updateState.status === "available" &&
                    updateState.info.body && (
                      <div className="mt-3 max-h-32 w-full max-w-md overflow-y-auto whitespace-pre-wrap rounded-xl border border-border/70 bg-muted/35 p-3 text-left text-xs text-muted-foreground">
                        {updateState.info.body}
                      </div>
                    )}
                </div>
              );
            })()}

            <SettingsCard title="应用信息与数据">
              <SettingRow title="启动后自动检查更新">
                <Switch
                  aria-label="自动检查更新"
                  checked={form.autoCheckUpdates}
                  onCheckedChange={(v) =>
                    void updateSettingImmediate({ autoCheckUpdates: v })
                  }
                />
              </SettingRow>

              <SettingRow
                title="应用数据目录"
                description={
                  <span
                    title={storageStats?.appDataDir || ""}
                    className="block max-w-md truncate font-mono"
                  >
                    {storageStats?.appDataDir || "—"}
                  </span>
                }
              >
                <Button
                  type="button"
                  variant="outline"
                  size="xs"
                  onClick={() =>
                    void api
                      .openAppDataDir()
                      .catch((err) =>
                        pushToast("error", extractErrorMessage(err)),
                      )
                  }
                >
                  <AppIcon name="folder-open" size={13} />
                  打开目录
                </Button>
              </SettingRow>

              <SettingRow title="项目主页">
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  onClick={() => {
                    if (!isGitHubReleaseConfigured()) {
                      pushToast(
                        "info",
                        "请先在 src/lib/appMeta.ts 填写 GitHub 仓库地址",
                      );
                      return;
                    }
                    void openGitHubHomepage().catch((err) =>
                      pushToast("error", extractErrorMessage(err)),
                    );
                  }}
                >
                  <span>GitHub</span>
                  <AppIcon name="external-link" size={13} />
                </Button>
              </SettingRow>

              <SettingRow title="开源许可">
                <span className="text-xs text-muted-foreground">
                  MIT License
                </span>
              </SettingRow>
            </SettingsCard>
          </motion.div>
        </TabsContent>
      </Tabs>

      {/* Storage Root Migration Dialog */}
      <Dialog
        open={Boolean(pendingMigrate)}
        onOpenChange={(isOpen) =>
          !isOpen && !migratingStorage && setPendingMigrate(null)
        }
      >
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>
              {pendingMigrate?.kind === "patch_repo"
                ? "更改补丁仓库位置"
                : "更改存档备份位置"}
            </DialogTitle>
          </DialogHeader>
          {pendingMigrate && (
            <div className="space-y-2.5 text-xs">
              <p className="text-muted-foreground">
                是否将原目录中的已有文件一起移动到新目录，并自动更新本地记录？
              </p>
              <div className="space-y-1.5 rounded-lg border border-border/75 bg-secondary/25 p-3 font-mono text-[11px]">
                <div className="truncate text-muted-foreground">
                  原目录：{pendingMigrate.oldRoot}
                </div>
                <div className="truncate font-medium text-foreground">
                  新目录：{pendingMigrate.newRoot}
                </div>
              </div>
            </div>
          )}
          <DialogFooter>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={migratingStorage}
              onClick={() => setPendingMigrate(null)}
            >
              取消
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={migratingStorage}
              onClick={() => void executeStorageMigration(false)}
            >
              仅更改路径
            </Button>
            <Button
              type="button"
              variant="default"
              size="sm"
              disabled={migratingStorage}
              onClick={() => void executeStorageMigration(true)}
            >
              {migratingStorage ? "迁移中..." : "迁移现有文件"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
