import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  mobileBridge,
  type ActiveConnectionStatus,
  type LinkSessionSummary,
  type LinkSkill,
  type NearbyComputer,
  type OfflineComputerCache,
  type PairedComputer,
  type PendingPairingSession,
} from "./bridge";
import { ComputerSheet } from "./components/ComputerSheet";
import { TabBar, type MainTab } from "./components/TabBar";
import { useVisualViewport } from "./hooks/useVisualViewport";
import { getStrings } from "./i18n/strings";
import { ActiveChat } from "./screens/ActiveChat";
import { useChatLibrary, forgetLibrary } from "./state/library";
import { forgetDrafts } from "./state/drafts";
import { useNotificationRoute } from "./hooks/useNotificationRoute";
import { ConversationsScreen, type WorkspaceGroup } from "./screens/ConversationsScreen";
import { FilesScreen } from "./screens/FilesScreen";
import { SettingsScreen, type SettingsPage } from "./screens/SettingsScreen";
import { WorkspaceSessionsScreen } from "./screens/WorkspaceSessionsScreen";
import {
  loadPreferences,
  resolveEffectiveLanguage,
  resolveEffectiveTheme,
  savePreferences,
  type MobilePreferences,
} from "./state/preferences";
import { workspaceDisplayName } from "./utils/format";

const RECONNECT_BACKOFF_MS = [500, 1500, 3000, 6000, 10000];

type ChatRoute =
  | { kind: "home" }
  | { kind: "workspace"; key: string; path: string | null; name: string }
  | {
      kind: "chat";
      sessionId: string;
      device: string;
      creating?: boolean;
      interaction?: string;
      fromWorkspace: { key: string; path: string | null; name: string } | null;
    };

export function App() {
  useVisualViewport();

  const [prefs, setPrefs] = useState<MobilePreferences>(() => loadPreferences());
  const [tab, setTab] = useState<MainTab>("chats");
  const [chatRoute, setChatRoute] = useState<ChatRoute>({ kind: "home" });
  const [settingsPage, setSettingsPage] = useState<SettingsPage>("home");
  const [filesJumpWorkspace, setFilesJumpWorkspace] = useState<string | null>(null);
  const [computerSheetOpen, setComputerSheetOpen] = useState(false);

  const [fingerprint, setFingerprint] = useState("");
  const [initialized, setInitialized] = useState(false);
  const [dialog, setDialog] = useState<{ message: string; finish: (yes: boolean) => void } | null>(null);
  const cancelDialog = useRef<(() => void) | null>(null);
  const confirmAction = useCallback(
    (message: string, signal?: AbortSignal) =>
      new Promise<boolean>((resolve) => {
        cancelDialog.current?.();
        const cancel = () => finish(false);
        const finish = (yes: boolean) => {
          signal?.removeEventListener("abort", cancel);
          cancelDialog.current = null;
          setDialog(null);
          resolve(yes);
        };
        signal?.addEventListener("abort", cancel, { once: true });
        cancelDialog.current = cancel;
        setDialog({ message, finish });
      }),
    [],
  );
  const [computers, setComputers] = useState<PairedComputer[]>([]);
  const [nearby, setNearby] = useState<NearbyComputer[]>([]);
  const [status, setStatus] = useState<ActiveConnectionStatus>({
    connection_id: 0,
    connected: false,
    device_id: null,
    name: null,
    metrics: null,
    state: null,
  });
  const [offlineCache, setOfflineCache] = useState<OfflineComputerCache | null>(null);
  const [skills, setSkills] = useState<LinkSkill[]>([]);
  const [dialError, setDialError] = useState("");
  const [reconnecting, setReconnecting] = useState(false);
  const [pendingPair, setPendingPair] = useState<PendingPairingSession | null>(null);
  const [cacheDevice, setCacheDevice] = useState("");
  const [cacheEnabled, setCacheEnabled] = useState(false);
  const cacheRequest = useRef(0);
  const switching = useRef(false);
  const refreshSeq = useRef(0);
  const [busy, setBusy] = useState(false);
  const [toast, setToast] = useState<string | null>(null);

  const manualDisconnectRef = useRef(false);
  const reconnectTimerRef = useRef<number | null>(null);
  const reconnectAttemptRef = useRef(0);
  const reconnectInFlightRef = useRef(false);
  const statusRef = useRef(status);
  const computersRef = useRef(computers);
  const prefsRef = useRef(prefs);
  statusRef.current = status;
  computersRef.current = computers;
  prefsRef.current = prefs;

  const lang = resolveEffectiveLanguage(prefs.language);
  const strings = useMemo(() => getStrings(lang), [lang]);
  const theme = resolveEffectiveTheme(prefs.theme);

  // Sync theme & font scale onto document root.
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    document.documentElement.style.setProperty("--font-scale", String(prefs.fontScale));
  }, [theme, prefs.fontScale]);

  const showError = useCallback((msg: string) => {
    setToast(msg);
    window.setTimeout(() => {
      setToast((cur) => (cur === msg ? null : cur));
    }, 4500);
  }, []);

  const updatePrefs = useCallback((patch: Partial<MobilePreferences>) => {
    setPrefs((prev) => {
      const next = { ...prev, ...patch };
      savePreferences(next);
      return next;
    });
  }, []);

  const clearReconnectTimer = useCallback(() => {
    if (reconnectTimerRef.current !== null) {
      window.clearTimeout(reconnectTimerRef.current);
      reconnectTimerRef.current = null;
    }
  }, []);

  const loadCacheForPreferred = useCallback(async (list: PairedComputer[]) => {
    const preferred = list.find((c) => c.device_id === prefsRef.current.lastComputerId) ?? list[0];
    if (!preferred) return;
    try {
      const request = ++cacheRequest.current;
      const cached = await mobileBridge.loadOfflineCache(preferred.device_id);
      if (
        request === cacheRequest.current &&
        !statusRef.current.connected &&
        computersRef.current.some((c) => c.device_id === preferred.device_id)
      ) {
        setCacheDevice(preferred.device_id);
        setOfflineCache(cached);
      }
    } catch {
      // Ignore cache read error
    }
  }, []);

  const attemptAutoReconnect = useCallback(
    async (resetBackoff: boolean) => {
      if (switching.current || manualDisconnectRef.current || statusRef.current.connected) {
        setReconnecting(false);
        clearReconnectTimer();
        return;
      }
      const list = computersRef.current;
      const preferred = list.find((c) => c.device_id === prefsRef.current.lastComputerId) ?? list[0];
      if (!preferred) {
        setReconnecting(false);
        return;
      }
      if (reconnectInFlightRef.current) return;

      if (resetBackoff) {
        reconnectAttemptRef.current = 0;
        clearReconnectTimer();
      }
      reconnectInFlightRef.current = true;
      setReconnecting(true);
      try {
        const next = await mobileBridge.connectComputer(preferred.device_id, prefsRef.current.phoneName);
        if (switching.current || manualDisconnectRef.current) return;
        refreshSeq.current++;
        reconnectAttemptRef.current = 0;
        clearReconnectTimer();
        setStatus(next);
        setDialError("");
        setReconnecting(false);
        statusRef.current = next;
        updatePrefs({ lastComputerId: preferred.device_id });
      } catch (error) {
        if (switching.current || manualDisconnectRef.current) return;
        if (/unpaired|rejected|version:|paired computer not found/i.test(String(error))) {
          manualDisconnectRef.current = true;
          setReconnecting(false);
          showError(String(error));
          if (/unpaired|paired computer not found/i.test(String(error))) {
            await mobileBridge.removeComputer(preferred.device_id, false).catch(() => {});
            forgetDrafts(preferred.device_id);
            forgetLibrary(preferred.device_id);
            cacheRequest.current++;
            setComputers(await mobileBridge.listComputers());
            setStatus({
              connected: false,
              connection_id: 0,
              device_id: null,
              name: null,
              state: null,
              metrics: null,
            });
            updatePrefs({ lastComputerId: null });
            setChatRoute({ kind: "home" });
            setOfflineCache(null);
          }
          return;
        }
        setDialError(String(error));
        const idx = Math.min(reconnectAttemptRef.current, RECONNECT_BACKOFF_MS.length - 1);
        const delay = RECONNECT_BACKOFF_MS[idx];
        reconnectAttemptRef.current += 1;
        clearReconnectTimer();
        if (!manualDisconnectRef.current && !statusRef.current.connected) {
          reconnectTimerRef.current = window.setTimeout(() => {
            reconnectTimerRef.current = null;
            void attemptAutoReconnect(false);
          }, delay);
        } else {
          setReconnecting(false);
        }
      } finally {
        reconnectInFlightRef.current = false;
      }
    },
    [clearReconnectTimer, showError, updatePrefs],
  );

  const refreshState = useCallback(async () => {
    try {
      const request = ++refreshSeq.current;
      const [id, list, lan, conn] = await Promise.all([
        mobileBridge.identity(),
        mobileBridge.listComputers(),
        mobileBridge.listNearby(),
        mobileBridge.connectionStatus(),
      ]);
      if (request !== refreshSeq.current || switching.current || reconnectInFlightRef.current) return;
      setInitialized(true);
      setFingerprint(id.fingerprint);
      setComputers(list);
      computersRef.current = list;
      setNearby(lan);
      setStatus(conn);
      statusRef.current = conn;

      if (!conn.connected && list.length > 0) {
        void loadCacheForPreferred(list);
        if (
          !manualDisconnectRef.current &&
          !reconnectInFlightRef.current &&
          reconnectTimerRef.current === null
        ) {
          void attemptAutoReconnect(true);
        }
      }
    } catch (e) {
      showError(String(e));
    }
  }, [attemptAutoReconnect, loadCacheForPreferred, showError]);

  // Event-driven Rust push subscriptions + lightweight 15s health fallback (replaces 350ms/2s polling).
  useEffect(() => {
    void refreshState();
    void mobileBridge
      .cacheEnabled()
      .then(setCacheEnabled)
      .catch(() => {});

    const unlisteners: Array<() => void> = [];
    let disposed = false;

    const bind = async () => {
      try {
        const u1 = await mobileBridge.listenStatus((next) => {
          if (
            switching.current ||
            next.connection_id !== statusRef.current.connection_id ||
            !statusRef.current.connected
          )
            return;
          refreshSeq.current++;
          setStatus(next);
          statusRef.current = next;
          if (next.connected) {
            setDialError("");
            reconnectAttemptRef.current = 0;
            clearReconnectTimer();
            setReconnecting(false);
          }
        });
        const u3 = await mobileBridge.listenNearby((lan) => {
          setNearby(lan);
          if (
            !statusRef.current.connected &&
            !manualDisconnectRef.current &&
            computersRef.current.length > 0 &&
            lan.length > 0
          ) {
            void attemptAutoReconnect(true);
          }
        });
        const u4 = await mobileBridge.listenDisconnected(({ device_id, connection_id }) => {
          const prev = statusRef.current;
          if (switching.current || device_id !== prev.device_id || connection_id !== prev.connection_id)
            return;
          refreshSeq.current++;
          const next = { ...prev, connected: false, metrics: null, state: null };
          statusRef.current = next;
          setStatus(next);
          void loadCacheForPreferred(computersRef.current);
          if (!manualDisconnectRef.current) {
            void attemptAutoReconnect(true);
          }
        });
        if (disposed) {
          u1();
          u3();
          u4();
        } else {
          unlisteners.push(u1, u3, u4);
        }
      } catch {
        // Fallback when running in plain browser without Tauri event bus
      }
    };
    void bind();

    const healthTimer = window.setInterval(() => {
      void refreshState();
    }, 15_000);

    return () => {
      disposed = true;
      window.clearInterval(healthTimer);
      clearReconnectTimer();
      for (const unlisten of unlisteners) unlisten();
    };
  }, [attemptAutoReconnect, clearReconnectTimer, loadCacheForPreferred, refreshState]);

  useEffect(() => {
    const onVisibility = () => {
      const hidden = document.visibilityState !== "visible";
      void mobileBridge.setAway(hidden).catch(() => {});
      if (!hidden && !statusRef.current.connected && !manualDisconnectRef.current) {
        void attemptAutoReconnect(true);
      }
    };
    const onOnline = () => {
      if (!statusRef.current.connected && !manualDisconnectRef.current) {
        void attemptAutoReconnect(true);
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("online", onOnline);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("online", onOnline);
    };
  }, [attemptAutoReconnect]);

  const connectComputer = async (deviceId: string) => {
    if (switching.current) return false;
    switching.current = true;
    refreshSeq.current++;
    setChatRoute({ kind: "home" });
    setReconnecting(false);
    setSkills([]);
    setOfflineCache(null);
    setDialError("");
    setFilesJumpWorkspace(null);
    manualDisconnectRef.current = false;
    clearReconnectTimer();
    reconnectAttemptRef.current = 0;
    setBusy(true);
    try {
      const next = await mobileBridge.connectComputer(deviceId, prefs.phoneName);
      setStatus(next);
      setReconnecting(false);
      updatePrefs({ lastComputerId: deviceId });
      statusRef.current = next;
      return true;
    } catch (e) {
      manualDisconnectRef.current = true;
      const after = await mobileBridge.connectionStatus();
      statusRef.current = after;
      setStatus(after);
      showError(String(e));
      return false;
    } finally {
      switching.current = false;
      setBusy(false);
    }
  };

  const disconnectComputer = async () => {
    manualDisconnectRef.current = true;
    refreshSeq.current++;
    clearReconnectTimer();
    setReconnecting(false);
    setBusy(true);
    try {
      await mobileBridge.disconnect();
      statusRef.current = {
        connection_id: 0,
        connected: false,
        device_id: null,
        name: null,
        metrics: null,
        state: null,
      };
      setStatus(statusRef.current);
      void loadCacheForPreferred(computersRef.current);
      setChatRoute({ kind: "home" });
    } catch (e) {
      showError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const reconnectNow = useCallback(() => {
    manualDisconnectRef.current = false;
    void attemptAutoReconnect(true);
  }, [attemptAutoReconnect]);

  const startPairUri = async (uri: string) => {
    setBusy(true);
    try {
      const pending = await mobileBridge.beginPairing({
        uri,
        phoneName: prefs.phoneName,
      });
      setPendingPair(pending);
    } catch (e) {
      showError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const startPairNearby = async (pc: NearbyComputer) => {
    setBusy(true);
    try {
      const pending = await mobileBridge.beginPairing({
        nearbyPubkeyB64url: pc.public_key_b64url,
        nearbyAddrs: pc.addrs,
        phoneName: prefs.phoneName,
      });
      setPendingPair(pending);
    } catch (e) {
      showError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const confirmPairing = async (accept: boolean) => {
    setBusy(true);
    try {
      const paired = await mobileBridge.finishPairing(accept);
      setPendingPair(null);
      setComputers(await mobileBridge.listComputers());
      if (accept) {
        await connectComputer(paired.device_id);
        setSettingsPage("home");
        setTab("chats");
      }
    } catch (e) {
      setPendingPair(null);
      if (accept) showError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const device = status.device_id ?? prefs.lastComputerId ?? computers[0]?.device_id ?? "";
  const library = useChatLibrary(device);
  const openChat = (
    sessionId: string,
    fromWorkspace: Extract<ChatRoute, { kind: "chat" }>["fromWorkspace"],
  ) => setChatRoute({ kind: "chat", sessionId, device, fromWorkspace });

  const resumeChat = useNotificationRoute(
    computers,
    initialized,
    status,
    reconnecting,
    prefs.lastComputerId,
    connectComputer,
    (sessionId, desktop, interaction) => {
      setTab("chats");
      setComputerSheetOpen(false);
      setChatRoute({ kind: "chat", sessionId, device: desktop, fromWorkspace: null, interaction });
    },
    strings,
    showError,
    confirmAction,
  );

  const effectiveStatus = useMemo<ActiveConnectionStatus>(() => {
    if (status.connected) return status;
    if (cacheEnabled && cacheDevice === device && offlineCache?.state) {
      return {
        ...status,
        name: computers.find((c) => c.device_id === device)?.name ?? null,
        state: offlineCache.state,
      };
    }
    return status;
  }, [offlineCache, status, cacheDevice, cacheEnabled, device, computers]);

  const clients = effectiveStatus.state?.clients ?? [];
  const exposedSupportedClients = useMemo(
    () => clients.filter((c) => c.supported && c.enabled),
    [clients],
  );

  const selectedClient = useMemo(() => {
    const devId = status.device_id;
    const saved = devId ? prefs.selectedClientByComputer[devId] : undefined;
    if (saved === "all" && exposedSupportedClients.length >= 2) {
      return "all";
    }
    if (saved && clients.some((c) => c.id === saved && c.supported)) {
      return saved;
    }
    return exposedSupportedClients[0]?.id ?? clients.find((c) => c.supported)?.id ?? "cursor";
  }, [clients, exposedSupportedClients, prefs.selectedClientByComputer, status.device_id]);

  const activeClientObj = useMemo(
    () => (selectedClient === "all" ? null : (clients.find((c) => c.id === selectedClient) ?? null)),
    [clients, selectedClient],
  );

  const selectedClientLabel =
    selectedClient === "all" ? strings.allExposedClients : (activeClientObj?.label ?? "Cursor");

  const selectedClientExposed =
    selectedClient === "all"
      ? exposedSupportedClients.length > 0
      : Boolean(activeClientObj?.supported && activeClientObj?.enabled);

  const selectedClientReady =
    selectedClient === "all"
      ? exposedSupportedClients.some((c) => c.ready)
      : Boolean(activeClientObj?.ready);

  const selectClient = useCallback(
    (clientId: string) => {
      if (!status.device_id) return;
      updatePrefs({
        selectedClientByComputer: {
          ...prefs.selectedClientByComputer,
          [status.device_id]: clientId,
        },
      });
    },
    [prefs.selectedClientByComputer, status.device_id, updatePrefs],
  );

  const effectiveRpcClient =
    selectedClient === "all" ? (exposedSupportedClients[0]?.id ?? "cursor") : selectedClient;

  // Preload enabled skills when connected so `/` slash completion works immediately in ChatScreen.
  useEffect(() => {
    if (!status.connected || !selectedClientReady) return;
    let active = true;
    void mobileBridge
      .listSkills(effectiveRpcClient)
      .then((list) => {
        if (active) setSkills(list);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [status.connected, selectedClientReady, effectiveRpcClient, status.connection_id]);

  const createNewChat = (workspace?: string) => {
    if (!status.connected || !selectedClientReady) return;
    const fromWorkspace = workspace
      ? { key: workspace, path: workspace, name: workspaceDisplayName(workspace) }
      : null;
    setChatRoute({
      kind: "chat",
      creating: true,
      device,
      sessionId: `draft:\${workspace??""}`,
      fromWorkspace,
    });
  };

  const sessions = effectiveStatus.state?.sessions ?? [];
  const pendingBadge = useMemo(
    () => sessions.reduce((acc, s) => acc + (s.pending_approvals || 0), 0),
    [sessions],
  );

  const activeSessionSummary: LinkSessionSummary | null =
    chatRoute.kind === "chat"
      ? (sessions.find((s) => s.session_id === chatRoute.sessionId) ?? null)
      : null;

  const workspaceSessions = useMemo(() => {
    if (chatRoute.kind !== "workspace") return [];
    return sessions
      .filter((s) => {
        const clientOk = selectedClient === "all" || s.client === selectedClient;
        const wsOk =
          chatRoute.path === null
            ? !s.workspace_path || !s.workspace_path.trim()
            : s.workspace_path === chatRoute.path || s.workspace_paths?.includes(chatRoute.path);
        return clientOk && wsOk && !s.archived;
      })
      .sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned) || b.updated_at_ms - a.updated_at_ms);
  }, [chatRoute, selectedClient, sessions]);

  const showTabBar =
    (tab === "chats" && chatRoute.kind === "home") ||
    tab === "files" ||
    (tab === "settings" && settingsPage === "home");

  return (
    <div className="app-root">
      {dialog && (
        <div className="sheet-backdrop" role="dialog" aria-modal="true">
          <div className="sheet padded-card">
            <p>{dialog.message}</p>
            <div className="approval-actions">
              <button className="secondary-btn" onClick={() => dialog.finish(false)}>
                {strings.cancel}
              </button>
              <button className="primary-btn" onClick={() => dialog.finish(true)}>
                {strings.confirmAction}
              </button>
            </div>
          </div>
        </div>
      )}
      {toast && (
        <div className="toast" onClick={() => setToast(null)}>
          {toast}
        </div>
      )}

      <div className="app-body">
        <div style={{ display: tab === "chats" && chatRoute.kind === "home" ? "contents" : "none" }}>
          <ConversationsScreen
            library={library}
            key={device}
            onOpenChat={(id) => openChat(id, null)}
            syncing={Boolean(activeClientObj?.connected && !activeClientObj.ready)}
            dialError={dialError}
            syncedMs={cacheDevice === device ? offlineCache?.synced_ms : undefined}
            status={effectiveStatus}
            computers={computers}
            selectedClient={selectedClient}
            selectedClientLabel={selectedClientLabel}
            selectedClientReady={selectedClientReady}
            selectedClientExposed={selectedClientExposed}
            reconnecting={reconnecting}
            offlineMode={!status.connected && computers.length > 0}
            lang={lang}
            strings={strings}
            busy={busy}
            onOpenComputerSheet={() => setComputerSheetOpen(true)}
            onOpenWorkspaceSessions={(group: WorkspaceGroup) =>
              setChatRoute({
                kind: "workspace",
                key: group.key,
                path: group.path,
                name: group.name,
              })
            }
            onCreateChat={(ws) => void createNewChat(ws)}
            onConnectComputer={(id) => void connectComputer(id)}
            onReconnectNow={reconnectNow}
            onLaunchCursor={async () => {
              try {
                await mobileBridge.launchCursor();
              } catch (e) {
                showError(String(e));
              }
            }}
            onGoPair={() => {
              setTab("settings");
              setSettingsPage("pair");
            }}
          />
        </div>

        {tab === "chats" && chatRoute.kind === "workspace" && (
          <WorkspaceSessionsScreen
            workspaceName={chatRoute.name}
            workspacePath={chatRoute.path}
            computerName={`${status.name || "Desktop"} · ${selectedClientLabel}`}
            sessions={workspaceSessions}
            lang={lang}
            strings={strings}
            busy={busy || !status.connected || !selectedClientReady}
            onBack={() => setChatRoute({ kind: "home" })}
            onOpenChat={(s) =>
              void openChat(s.session_id, {
                key: chatRoute.key,
                path: chatRoute.path,
                name: chatRoute.name,
              })
            }
            onCreateChat={(ws) => void createNewChat(ws)}
          />
        )}

        {tab === "chats" && chatRoute.kind === "chat" && (
          <ActiveChat
            library={library}
            key={JSON.stringify([chatRoute.device, chatRoute.sessionId, chatRoute.interaction])}
            device={chatRoute.device}
            status={effectiveStatus}
            session={
              chatRoute.creating
                ? {
                    session_id: chatRoute.sessionId,
                    title: strings.newDraft,
                    client: effectiveRpcClient,
                    workspace_path: chatRoute.fromWorkspace?.path ?? null,
                    state: "idle",
                    pending_approvals: 0,
                    updated_at_ms: 0,
                    hydrated: true,
                  }
                : activeSessionSummary
            }
            sessionId={chatRoute.sessionId}
            creating={!!chatRoute.creating}
            interaction={chatRoute.interaction}
            workspace={chatRoute.fromWorkspace?.path}
            cached={
              cacheEnabled && cacheDevice === chatRoute.device
                ? (offlineCache?.sessions[chatRoute.sessionId] ?? null)
                : null
            }
            skills={skills}
            prefs={prefs}
            updatePrefs={updatePrefs}
            lang={lang}
            strings={strings}
            reconnecting={reconnecting}
            onReconnect={reconnectNow}
            onBack={() =>
              setChatRoute(
                chatRoute.fromWorkspace
                  ? { kind: "workspace", ...chatRoute.fromWorkspace }
                  : { kind: "home" },
              )
            }
            onCreated={(id) => openChat(id, chatRoute.fromWorkspace)}
            onFiles={(ws) => {
              setFilesJumpWorkspace(ws);
              setTab("files");
            }}
            onError={showError}
          />
        )}

        {tab === "files" && (
          <FilesScreen
            status={status}
            selectedClient={selectedClient}
            selectedClientLabel={selectedClientLabel}
            selectedClientReady={selectedClientReady}
            selectedClientExposed={selectedClientExposed}
            initialWorkspace={filesJumpWorkspace}
            onClearInitialWorkspace={() => setFilesJumpWorkspace(null)}
            strings={strings}
            onOpenComputerSheet={() => setComputerSheetOpen(true)}
            onError={showError}
          />
        )}

        {tab === "settings" && (
          <SettingsScreen
            page={settingsPage}
            onNavigate={setSettingsPage}
            prefs={prefs}
            onUpdatePrefs={updatePrefs}
            fingerprint={fingerprint}
            computers={computers}
            nearby={nearby}
            status={status}
            selectedClient={selectedClient}
            selectedClientLabel={selectedClientLabel}
            pendingPair={pendingPair}
            busy={busy}
            strings={strings}
            onStartPairUri={startPairUri}
            onStartPairNearby={startPairNearby}
            onConfirmPairing={confirmPairing}
            onConnectComputer={connectComputer}
            onDisconnectComputer={disconnectComputer}
            cacheEnabled={cacheEnabled}
            onConfigureCache={async (enabled) => {
              if (!(await confirmAction(strings.clearCache + "?"))) return;
              try {
                await mobileBridge.configureCache(enabled);
                cacheRequest.current++;
                setCacheEnabled(enabled);
                setOfflineCache(null);
              } catch (e) {
                showError(String(e));
              }
            }}
            onRemoveComputer={async (id) => {
              const revoke = status.connected && status.device_id === id;
              if (!(await confirmAction(revoke ? strings.revoke : strings.removeLocal))) return;
              try {
                if (device === id) manualDisconnectRef.current = true;
                await mobileBridge.removeComputer(id, revoke);
                forgetDrafts(id);
                forgetLibrary(id);
                if (device === id) {
                  setOfflineCache(null);
                  setChatRoute({ kind: "home" });
                  updatePrefs({ lastComputerId: null });
                }
                await refreshState();
              } catch (e) {
                showError(String(e));
              }
            }}
          />
        )}
      </div>

      {showTabBar && (
        <TabBar
          active={tab}
          onSelect={(next) => {
            setTab(next);
            if (next === "chats") setChatRoute({ kind: "home" });
            if (next === "settings") setSettingsPage("home");
          }}
          strings={strings}
          pendingBadge={pendingBadge}
        />
      )}

      <ComputerSheet
        onResume={resumeChat}
        cacheEnabled={cacheEnabled}
        open={computerSheetOpen}
        onClose={() => setComputerSheetOpen(false)}
        computers={computers}
        status={status}
        selectedClient={selectedClient}
        onSelectClient={selectClient}
        busy={busy}
        strings={strings}
        onConnect={(id) => void connectComputer(id)}
        onDisconnect={() => void disconnectComputer()}
        onGoPair={() => {
          setTab("settings");
          setSettingsPage("pair");
        }}
      />
    </div>
  );
}
