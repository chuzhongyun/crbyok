import { useEffect, useState } from "react";
import { mobileBridge } from "../bridge";
import type { ActiveConnectionStatus, LinkClientStatus, PairedComputer } from "../bridge";
import type { Strings } from "../i18n/strings";
import { formatPathBadge } from "../utils/format";

interface ComputerSheetProps {
  cacheEnabled: boolean;
  onResume: (device: string, sid: string) => void;
  open: boolean;
  onClose: () => void;
  computers: PairedComputer[];
  status: ActiveConnectionStatus;
  selectedClient: string;
  onSelectClient: (clientId: string) => void;
  busy: boolean;
  strings: Strings;
  onConnect: (deviceId: string) => void;
  onDisconnect: () => void;
  onGoPair: () => void;
}

function clientStatusMeta(client: LinkClientStatus, strings: Strings): { dot: string; label: string } {
  if (!client.supported) {
    return { dot: "dot-offline", label: strings.clientComingSoon };
  }
  if (!client.enabled) {
    return { dot: "dot-offline", label: strings.clientNotExposed };
  }
  if (client.connected) {
    return { dot: "dot-online", label: strings.clientConnected };
  }
  return { dot: "dot-warn", label: strings.clientWaiting };
}

function CachedSessions({
  device,
  strings: t,
  resume,
  busy,
}: {
  device: string;
  strings: Strings;
  resume: (sid: string) => void;
  busy: boolean;
}) {
  const [rows, setRows] = useState<{
    synced: number;
    sessions: { sid: string; title: string; pending: boolean; active: boolean }[];
  }>();
  useEffect(() => {
    let current = true;
    void mobileBridge
      .loadOfflineCache(device)
      .then((cache) => {
        if (!current || !cache?.state || !cache.synced_ms) return;
        const sessions = cache.state.sessions
          .filter((s) => !s.archived && s.client === "cursor")
          .map((s) => ({
            sid: s.session_id,
            title: s.title,
            pending: !!s.pending_approvals || s.state === "awaiting_input",
            active: s.state === "running" || !!s.tasks?.length,
          }))
          .sort((a, b) => Number(b.pending) - Number(a.pending) || Number(b.active) - Number(a.active))
          .slice(0, 3);
        setRows({ synced: cache.synced_ms, sessions });
      })
      .catch(() => {});
    return () => {
      current = false;
    };
  }, [device]);
  if (!rows?.sessions.length) return null;
  return (
    <div className="cached-sessions">
      <small>
        {t.cacheTime} · {new Date(rows.synced).toLocaleString()}
      </small>
      {rows.sessions.map((row) => (
        <button key={row.sid} disabled={busy} onClick={() => resume(row.sid)}>
          <span>{row.pending ? t.statusAwaiting : row.active ? t.filterRunning : t.resumeSession}</span>
          {row.title} ›
        </button>
      ))}
    </div>
  );
}

export function ComputerSheet({
  cacheEnabled,
  onResume,
  open,
  onClose,
  computers,
  status,
  selectedClient,
  onSelectClient,
  busy,
  strings,
  onConnect,
  onDisconnect,
  onGoPair,
}: ComputerSheetProps) {
  if (!open) return null;

  const clients = status.state?.clients ?? [];
  const sessions = status.state?.sessions ?? [];
  const exposedSupported = clients.filter((c) => c.supported && c.enabled);
  const exposedNames = exposedSupported.map((c) => c.label).join(", ");

  return (
    <div className="sheet-backdrop" onClick={onClose}>
      <div className="sheet" onClick={(e) => e.stopPropagation()}>
        <div className="sheet-handle" />
        <div className="sheet-header">
          <strong>{strings.switchComputer}</strong>
          <button type="button" className="icon-text-btn" onClick={onClose}>
            {strings.done}
          </button>
        </div>

        <div className="sheet-subhint">{strings.sharedPairingHint}</div>

        <div className="sheet-list sheet-list-tall">
          {computers.length === 0 ? (
            <div className="empty-inline">{strings.noPairedComputers}</div>
          ) : (
            computers.map((pc) => {
              const active = status.connected && status.device_id === pc.device_id;
              return (
                <div key={pc.device_id}>
                  <div className="sheet-row">
                    <div className="sheet-row-main">
                      <div className="sheet-row-title">
                        <span className={`dot ${active ? "dot-online" : "dot-offline"}`} />
                        <span>{pc.name}</span>
                      </div>
                      <div className="muted-sm">
                        {active
                          ? `${formatPathBadge(status, strings)} · ${
                              exposedNames
                                ? `${strings.exposedClientsPrefix}${exposedNames}`
                                : strings.noExposedClients
                            }`
                          : pc.device_id.slice(0, 16) + "…"}
                      </div>
                    </div>
                    {active ? (
                      <button
                        type="button"
                        className="pill-btn"
                        disabled={busy}
                        onClick={() => {
                          onDisconnect();
                          onClose();
                        }}
                      >
                        {strings.disconnect}
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="pill-btn pill-btn-accent"
                        disabled={busy}
                        onClick={() => {
                          onConnect(pc.device_id);
                          onClose();
                        }}
                      >
                        {strings.connect}
                      </button>
                    )}
                  </div>
                  {!active && cacheEnabled && (
                    <CachedSessions
                      device={pc.device_id}
                      strings={strings}
                      busy={busy}
                      resume={(sid) => {
                        onClose();
                        onResume(pc.device_id, sid);
                      }}
                    />
                  )}
                </div>
              );
            })
          )}

          {status.connected && clients.length > 0 && (
            <div className="sheet-section">
              <div className="sheet-section-title">{strings.connectedClient}</div>

              {exposedSupported.length >= 2 && (
                <button
                  type="button"
                  className={`sheet-row sheet-row-btn ${selectedClient === "all" ? "is-selected" : ""}`}
                  onClick={() => {
                    onSelectClient("all");
                    onClose();
                  }}
                >
                  <div className="sheet-row-main">
                    <div className="sheet-row-title">
                      <span className="dot dot-online" />
                      <span>{strings.allExposedClients}</span>
                    </div>
                    <div className="muted-sm">{exposedNames}</div>
                  </div>
                  {selectedClient === "all" && <span className="check-mark">✓</span>}
                </button>
              )}

              {clients.map((client) => {
                const meta = clientStatusMeta(client, strings);
                const count = sessions.filter((s) => s.client === client.id).length;
                const active = selectedClient === client.id;
                const selectable = client.supported;
                return (
                  <button
                    key={client.id}
                    type="button"
                    disabled={!selectable}
                    className={`sheet-row sheet-row-btn ${active ? "is-selected" : ""} ${
                      !selectable ? "is-disabled" : ""
                    }`}
                    onClick={() => {
                      if (!selectable) return;
                      onSelectClient(client.id);
                      onClose();
                    }}
                  >
                    <div className="sheet-row-main">
                      <div className="sheet-row-title">
                        <span className={`dot ${meta.dot}`} />
                        <span>{client.label}</span>
                        {count > 0 && <span className="client-count-badge">{count}</span>}
                      </div>
                      <div className="muted-sm">{meta.label}</div>
                    </div>
                    {active && <span className="check-mark">✓</span>}
                  </button>
                );
              })}
            </div>
          )}
        </div>

        <button
          type="button"
          className="sheet-action-btn"
          onClick={() => {
            onClose();
            onGoPair();
          }}
        >
          + {strings.pairNewComputer}
        </button>
      </div>
    </div>
  );
}
