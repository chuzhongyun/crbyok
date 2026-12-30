import { useEffect, useState } from "react";
import {
  mobileBridge,
  type ActiveConnectionStatus,
  type LinkSkill,
  type NearbyComputer,
  type PairedComputer,
  type PendingPairingSession,
} from "../bridge";
import { QrScanner } from "../components/QrScanner";
import type { Strings } from "../i18n/strings";
import { localDeviceName } from "../state/preferences";
import type { FontScale, LanguageMode, MobilePreferences, ThemeMode } from "../state/preferences";
import { formatPathBadge, hashColor, initialChar } from "../utils/format";
import { isSpeechSupported, listSpeechVoices, speakText, stopSpeaking } from "../utils/speech";

export type SettingsPage =
  | "home"
  | "profile"
  | "computers"
  | "pair"
  | "skills"
  | "security"
  | "theme"
  | "language"
  | "fontSize"
  | "speech";

interface SettingsScreenProps {
  page: SettingsPage;
  onNavigate: (page: SettingsPage) => void;
  prefs: MobilePreferences;
  onUpdatePrefs: (patch: Partial<MobilePreferences>) => void;
  fingerprint: string;
  computers: PairedComputer[];
  nearby: NearbyComputer[];
  status: ActiveConnectionStatus;
  selectedClient: string;
  selectedClientLabel: string;
  pendingPair: PendingPairingSession | null;
  busy: boolean;
  strings: Strings;
  onStartPairUri: (uri: string) => Promise<void>;
  onStartPairNearby: (pc: NearbyComputer) => Promise<void>;
  onConfirmPairing: (accept: boolean) => Promise<void>;
  cacheEnabled: boolean;
  onConfigureCache: (enabled: boolean) => Promise<void>;
  onConnectComputer: (deviceId: string) => Promise<boolean>;
  onDisconnectComputer: () => Promise<void>;
  onRemoveComputer: (deviceId: string) => Promise<void>;
}

const FONT_SCALES: Array<{ scale: FontScale; label: string }> = [
  { scale: 0.9, label: "90% · 11" },
  { scale: 1, label: "100% · 12" },
  { scale: 1.15, label: "115% · 14" },
  { scale: 1.3, label: "130% · 16" },
];

export function SettingsScreen({
  page,
  onNavigate,
  prefs,
  onUpdatePrefs,
  fingerprint,
  computers,
  nearby,
  status,
  selectedClient,
  selectedClientLabel,
  pendingPair,
  busy,
  strings,
  onStartPairUri,
  onStartPairNearby,
  onConfirmPairing,
  cacheEnabled,
  onConfigureCache,
  onConnectComputer,
  onDisconnectComputer,
  onRemoveComputer,
}: SettingsScreenProps) {
  const [nameDraft, setNameDraft] = useState(prefs.phoneName);
  const [pairUri, setPairUri] = useState("");
  const [scannerOn, setScannerOn] = useState(false);
  const [skills, setSkills] = useState<LinkSkill[]>([]);
  const [skillsLoading, setSkillsLoading] = useState(false);
  const [skillFilter, setSkillFilter] = useState("");
  const [voices, setVoices] = useState<SpeechSynthesisVoice[]>([]);

  useEffect(() => {
    setNameDraft(prefs.phoneName);
  }, [prefs.phoneName]);

  useEffect(() => {
    if (page === "skills" && status.connected) {
      setSkillsLoading(true);
      const clientArg = selectedClient === "all" ? undefined : selectedClient;
      void mobileBridge
        .listSkills(clientArg)
        .then(setSkills)
        .catch(() => setSkills([]))
        .finally(() => setSkillsLoading(false));
    }
    if (page === "speech") {
      setVoices(listSpeechVoices());
    }
    if (page !== "pair") {
      setScannerOn(false);
    }
  }, [page, selectedClient, status.connected]);

  const onlineCount = status.connected ? 1 : 0;
  const themeLabel =
    prefs.theme === "light"
      ? strings.themeLight
      : prefs.theme === "dark"
        ? strings.themeDark
        : strings.followSystem;
  const langLabel =
    prefs.language === "zh"
      ? strings.langZh
      : prefs.language === "en"
        ? strings.langEn
        : strings.followSystem;
  const fontLabel = FONT_SCALES.find((f) => f.scale === prefs.fontScale)?.label ?? "100% · 12";
  const speechLabel = prefs.speechEnabled
    ? `${strings.enabled} · ${prefs.speechRate.toFixed(1)}x`
    : strings.notConfigured;

  const renderBackHeader = (title: string) => (
    <header className="nav-bar">
      <button type="button" className="nav-icon-btn" onClick={() => onNavigate("home")}>
        <svg
          viewBox="0 0 24 24"
          width="23"
          height="23"
          fill="none"
          stroke="currentColor"
          strokeWidth="2.1"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <polyline points="15 18 9 12 15 6" />
        </svg>
      </button>
      <div className="nav-title">{title}</div>
      <span className="nav-spacer" />
    </header>
  );

  if (page === "profile") {
    return (
      <div className="screen">
        {renderBackHeader(strings.myProfile)}
        <div className="screen-scroll settings-body">
          <div className="inset-card padded-card">
            <label className="field-label">{strings.setName}</label>
            <input
              className="text-input"
              value={nameDraft}
              onChange={(e) => setNameDraft(e.target.value)}
              placeholder={localDeviceName()}
            />
            <button
              type="button"
              className="primary-btn"
              onClick={() => {
                const next = nameDraft.trim() || localDeviceName();
                setNameDraft(next);
                onUpdatePrefs({ phoneName: next });
                onNavigate("home");
              }}
            >
              {strings.save}
            </button>
          </div>
        </div>
      </div>
    );
  }

  if (page === "computers") {
    return (
      <div className="screen">
        {renderBackHeader(strings.pairedComputers)}
        <div className="screen-scroll settings-body">
          <div className="inset-card">
            {computers.length === 0 ? (
              <div className="empty-inline">{strings.noPairedComputers}</div>
            ) : (
              computers.map((pc) => {
                const active = status.connected && status.device_id === pc.device_id;
                return (
                  <div key={pc.device_id} className="settings-row">
                    <div className="settings-row-main">
                      <div className="settings-row-title">
                        <span className={`dot ${active ? "dot-online" : "dot-offline"}`} />
                        <span>{pc.name}</span>
                      </div>
                      <div className="muted-sm">
                        {active
                          ? (() => {
                              const exposed = (status.state?.clients ?? [])
                                .filter((c) => c.supported && c.enabled)
                                .map((c) => c.label)
                                .join(", ");
                              return `${formatPathBadge(status, strings)} · ${
                                exposed
                                  ? `${strings.exposedClientsPrefix}${exposed}`
                                  : strings.noExposedClients
                              }`;
                            })()
                          : pc.device_id.slice(0, 18) + "…"}
                      </div>
                    </div>
                    <div className="inline-actions">
                      {active ? (
                        <button
                          type="button"
                          className="pill-btn"
                          disabled={busy}
                          onClick={() => void onDisconnectComputer()}
                        >
                          {strings.disconnect}
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="pill-btn pill-btn-accent"
                          disabled={busy}
                          onClick={() => void onConnectComputer(pc.device_id)}
                        >
                          {strings.connect}
                        </button>
                      )}
                      <button
                        type="button"
                        className="pill-btn pill-btn-danger"
                        disabled={busy}
                        onClick={() => void onRemoveComputer(pc.device_id)}
                      >
                        {strings.remove}
                      </button>
                    </div>
                  </div>
                );
              })
            )}
          </div>

          <button
            type="button"
            className="primary-btn full-width-btn"
            onClick={() => onNavigate("pair")}
          >
            + {strings.pairNewComputer}
          </button>
        </div>
      </div>
    );
  }

  if (page === "pair") {
    return (
      <div className="screen">
        {renderBackHeader(strings.pairNewComputer)}
        <div className="screen-scroll settings-body">
          {pendingPair && (
            <div className="inset-card padded-card safety-card">
              <strong>
                {strings.verifySafetyCode} · {pendingPair.desktop_name}
              </strong>
              <div className="muted-sm">{strings.verifySafetyHint}</div>
              <div className="safety-code">{pendingPair.safety_code}</div>
              {pendingPair.approval_required && (
                <div className="muted-sm">{strings.nearbyApproveHint}</div>
              )}
              <div className="approval-actions">
                <button
                  type="button"
                  className="primary-btn"
                  disabled={busy}
                  onClick={() => void onConfirmPairing(true)}
                >
                  {strings.confirmPair}
                </button>
                <button
                  type="button"
                  className="secondary-btn"
                  disabled={busy}
                  onClick={() => void onConfirmPairing(false)}
                >
                  {strings.cancel}
                </button>
              </div>
            </div>
          )}

          <div className="inset-card padded-card">
            <div className="row-between">
              <strong>{strings.scanQr}</strong>
              <button
                type="button"
                className="pill-btn pill-btn-accent"
                onClick={() => setScannerOn((v) => !v)}
              >
                {scannerOn ? strings.cancel : strings.scanQr}
              </button>
            </div>
            <QrScanner
              active={scannerOn}
              strings={strings}
              onDetected={(val) => {
                setScannerOn(false);
                setPairUri(val);
                void onStartPairUri(val);
              }}
            />
          </div>

          <div className="inset-card padded-card">
            <strong>{strings.pasteUri}</strong>
            <input
              className="text-input"
              value={pairUri}
              onChange={(e) => setPairUri(e.target.value)}
              placeholder={strings.pastePlaceholder}
            />
            <button
              type="button"
              className="primary-btn"
              disabled={busy || !pairUri.trim()}
              onClick={() => void onStartPairUri(pairUri.trim())}
            >
              {strings.connectVerify}
            </button>
          </div>

          {nearby.length > 0 && (
            <div className="inset-card">
              <div className="card-section-head">{strings.nearbyComputers}</div>
              {nearby.map((pc) => (
                <div key={pc.fullname} className="settings-row">
                  <div className="settings-row-main">
                    <div className="settings-row-title">{pc.name}</div>
                    <div className="muted-sm">{pc.pairing ? strings.waitingPair : strings.online}</div>
                  </div>
                  <button
                    type="button"
                    className="pill-btn pill-btn-accent"
                    disabled={busy || !pc.pairing}
                    onClick={() => void onStartPairNearby(pc)}
                  >
                    {strings.startPair}
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    );
  }

  if (page === "skills") {
    const q = skillFilter.trim().toLowerCase();
    const filtered = skills.filter(
      (sk) => !q || sk.name.toLowerCase().includes(q) || sk.description.toLowerCase().includes(q),
    );
    const sourceLabel = (src: string) => {
      if (src === "user") return strings.skillUser;
      if (src === "workspace") return strings.skillWorkspace;
      if (src === "plugin") return strings.skillPlugin;
      if (src === "built_in") return strings.skillBuiltIn;
      if (src === "team") return strings.skillTeam;
      return strings.skillOther;
    };

    return (
      <div className="screen">
        {renderBackHeader(`${strings.skills} · ${selectedClientLabel}`)}
        <div className="screen-scroll settings-body">
          <div className="search-box">
            <input
              value={skillFilter}
              onChange={(e) => setSkillFilter(e.target.value)}
              placeholder={strings.searchPlaceholder}
            />
          </div>
          {skillsLoading ? (
            <div className="empty-inline">…</div>
          ) : filtered.length === 0 ? (
            <div className="empty-state">
              <div className="empty-title">{strings.noSkills}</div>
              <div className="empty-desc">{strings.noSkillsHint}</div>
            </div>
          ) : (
            <div className="inset-card">
              {filtered.map((sk) => (
                <details key={`${sk.source}-${sk.name}-${sk.folder_path}`} className="skill-item">
                  <summary className="skill-summary">
                    <div className="skill-head">
                      <span className="skill-name">{sk.name}</span>
                      <span className="skill-source">{sourceLabel(sk.source)}</span>
                    </div>
                    {sk.description && <div className="skill-desc">{sk.description}</div>}
                  </summary>
                  {sk.folder_path && <div className="skill-path">{sk.folder_path}</div>}
                </details>
              ))}
            </div>
          )}
        </div>
      </div>
    );
  }

  if (page === "security") {
    return (
      <div className="screen">
        {renderBackHeader(strings.security)}
        <div className="screen-scroll settings-body">
          <div className="inset-card">
            <label className="settings-row">
              {strings.cacheSetting}
              <input
                type="checkbox"
                checked={cacheEnabled}
                onChange={(e) => void onConfigureCache(e.target.checked)}
              />
            </label>
            <button className="settings-row" onClick={() => void onConfigureCache(cacheEnabled)}>
              {strings.clearCache}
            </button>
          </div>
          <div className="inset-card padded-card">
            <div className="security-badge">🔒 {strings.e2ee}</div>
            <p className="muted-sm">{strings.e2eeDesc}</p>
          </div>
          <div className="inset-card">
            <div className="settings-row">
              <span className="settings-label">{strings.localFingerprint}</span>
              <span className="mono-val">{fingerprint || "—"}</span>
            </div>
            <div className="settings-row">
              <span className="settings-label">{strings.connectedComputer}</span>
              <span className="settings-val">{status.name || strings.offline}</span>
            </div>
            <div className="settings-row">
              <span className="settings-label">{strings.transportPath}</span>
              <span className="settings-val">
                {status.connected ? formatPathBadge(status, strings) : strings.offline}
                {status.metrics?.dns_resolved != null &&
                  " · " + (status.metrics.dns_resolved ? strings.dnsOK : strings.dnsFailed)}
              </span>
            </div>
          </div>
        </div>
      </div>
    );
  }

  if (page === "theme") {
    const options: Array<{ mode: ThemeMode; label: string }> = [
      { mode: "system", label: strings.followSystem },
      { mode: "light", label: strings.themeLight },
      { mode: "dark", label: strings.themeDark },
    ];
    return (
      <div className="screen">
        {renderBackHeader(strings.theme)}
        <div className="screen-scroll settings-body">
          <div className="inset-card">
            {options.map((opt) => (
              <button
                key={opt.mode}
                type="button"
                className="settings-row settings-row-btn"
                onClick={() => onUpdatePrefs({ theme: opt.mode })}
              >
                <span>{opt.label}</span>
                {prefs.theme === opt.mode && <span className="check-mark">✓</span>}
              </button>
            ))}
          </div>
        </div>
      </div>
    );
  }

  if (page === "language") {
    const options: Array<{ mode: LanguageMode; label: string }> = [
      { mode: "system", label: strings.followSystem },
      { mode: "zh", label: strings.langZh },
      { mode: "en", label: strings.langEn },
    ];
    return (
      <div className="screen">
        {renderBackHeader(strings.language)}
        <div className="screen-scroll settings-body">
          <div className="inset-card">
            {options.map((opt) => (
              <button
                key={opt.mode}
                type="button"
                className="settings-row settings-row-btn"
                onClick={() => onUpdatePrefs({ language: opt.mode })}
              >
                <span>{opt.label}</span>
                {prefs.language === opt.mode && <span className="check-mark">✓</span>}
              </button>
            ))}
          </div>
        </div>
      </div>
    );
  }

  if (page === "fontSize") {
    return (
      <div className="screen">
        {renderBackHeader(strings.fontSize)}
        <div className="screen-scroll settings-body">
          <div className="inset-card">
            {FONT_SCALES.map((opt) => (
              <button
                key={opt.scale}
                type="button"
                className="settings-row settings-row-btn"
                onClick={() => onUpdatePrefs({ fontScale: opt.scale })}
              >
                <span>{opt.label}</span>
                {prefs.fontScale === opt.scale && <span className="check-mark">✓</span>}
              </button>
            ))}
          </div>
        </div>
      </div>
    );
  }

  if (page === "speech") {
    return (
      <div className="screen">
        {renderBackHeader(strings.voiceReadAloud)}
        <div className="screen-scroll settings-body">
          {!isSpeechSupported() ? (
            <div className="inset-card padded-card muted-sm">{strings.speechUnsupported}</div>
          ) : (
            <>
              <div className="inset-card">
                <div className="settings-row">
                  <span>{strings.voiceReadAloud}</span>
                  <input
                    type="checkbox"
                    className="ios-switch"
                    checked={prefs.speechEnabled}
                    onChange={(e) => {
                      if (!e.target.checked) stopSpeaking();
                      onUpdatePrefs({ speechEnabled: e.target.checked });
                    }}
                  />
                </div>
                <div className="settings-row">
                  <span>
                    {strings.speechRate} ({prefs.speechRate.toFixed(1)}x)
                  </span>
                  <input
                    type="range"
                    min="0.7"
                    max="1.6"
                    step="0.1"
                    value={prefs.speechRate}
                    onChange={(e) => onUpdatePrefs({ speechRate: Number(e.target.value) })}
                  />
                </div>
                {voices.length > 0 && (
                  <div className="settings-row">
                    <span>{strings.speechVoice}</span>
                    <select
                      className="compact-select"
                      value={prefs.speechVoiceUri}
                      onChange={(e) => onUpdatePrefs({ speechVoiceUri: e.target.value })}
                    >
                      <option value="">{strings.followSystem}</option>
                      {voices.map((v) => (
                        <option key={v.voiceURI} value={v.voiceURI}>
                          {v.name} ({v.lang})
                        </option>
                      ))}
                    </select>
                  </div>
                )}
              </div>
              <button
                type="button"
                className="primary-btn full-width-btn"
                onClick={() =>
                  void speakText(strings.speechTestText, {
                    rate: prefs.speechRate,
                    voiceUri: prefs.speechVoiceUri || undefined,
                  })
                }
              >
                {strings.speechTest}
              </button>
            </>
          )}
        </div>
      </div>
    );
  }

  return (
    <div className="screen">
      <header className="nav-bar">
        <span className="nav-spacer" />
        <div className="nav-title">{strings.settingsTitle}</div>
        <span className="nav-spacer" />
      </header>

      <div className="screen-scroll settings-body">
        <button type="button" className="inset-card profile-card" onClick={() => onNavigate("profile")}>
          <div className="profile-avatar" style={{ backgroundColor: hashColor(prefs.phoneName) }}>
            {initialChar(prefs.phoneName)}
          </div>
          <div className="profile-meta">
            <div className="profile-name">{prefs.phoneName || strings.setName}</div>
            <div className="muted-sm">{strings.myProfile}</div>
          </div>
          <span className="chevron">›</span>
        </button>

        <div className="inset-card">
          <button
            type="button"
            className="settings-row settings-row-btn"
            onClick={() => onNavigate("computers")}
          >
            <span className="settings-left">
              <span className="settings-icon">💻</span>
              <span>{strings.pairedComputers}</span>
            </span>
            <span className="settings-right">
              <span className="settings-val">
                {onlineCount}/{computers.length} {strings.online}
              </span>
              <span className="chevron">›</span>
            </span>
          </button>

          <button
            type="button"
            className="settings-row settings-row-btn"
            onClick={() => onNavigate("pair")}
          >
            <span className="settings-left">
              <span className="settings-icon">⊞</span>
              <span>{strings.pairNewComputer}</span>
            </span>
            <span className="chevron">›</span>
          </button>

          <button
            type="button"
            className="settings-row settings-row-btn"
            onClick={() => onNavigate("skills")}
          >
            <span className="settings-left">
              <span className="settings-icon">🔌</span>
              <span>{strings.skills}</span>
            </span>
            <span className="chevron">›</span>
          </button>

          <button
            type="button"
            className="settings-row settings-row-btn"
            onClick={() => onNavigate("security")}
          >
            <span className="settings-left">
              <span className="settings-icon">🔒</span>
              <span>{strings.security}</span>
            </span>
            <span className="settings-right">
              <span className="settings-val">{strings.e2ee}</span>
              <span className="chevron">›</span>
            </span>
          </button>
        </div>

        <div className="inset-card">
          <button
            type="button"
            className="settings-row settings-row-btn"
            onClick={() => onNavigate("theme")}
          >
            <span className="settings-left">
              <span className="settings-icon">🎨</span>
              <span>{strings.theme}</span>
            </span>
            <span className="settings-right">
              <span className="settings-val">{themeLabel}</span>
              <span className="chevron">›</span>
            </span>
          </button>

          <button
            type="button"
            className="settings-row settings-row-btn"
            onClick={() => onNavigate("language")}
          >
            <span className="settings-left">
              <span className="settings-icon">文</span>
              <span>{strings.language}</span>
            </span>
            <span className="settings-right">
              <span className="settings-val">{langLabel}</span>
              <span className="chevron">›</span>
            </span>
          </button>

          <button
            type="button"
            className="settings-row settings-row-btn"
            onClick={() => onNavigate("fontSize")}
          >
            <span className="settings-left">
              <span className="settings-icon">Aa</span>
              <span>{strings.fontSize}</span>
            </span>
            <span className="settings-right">
              <span className="settings-val">{fontLabel}</span>
              <span className="chevron">›</span>
            </span>
          </button>

          <button
            type="button"
            className="settings-row settings-row-btn"
            onClick={() => onNavigate("speech")}
          >
            <span className="settings-left">
              <span className="settings-icon">🔊</span>
              <span>{strings.voiceReadAloud}</span>
            </span>
            <span className="settings-right">
              <span className="settings-val">{speechLabel}</span>
              <span className="chevron">›</span>
            </span>
          </button>
        </div>
      </div>
    </div>
  );
}
