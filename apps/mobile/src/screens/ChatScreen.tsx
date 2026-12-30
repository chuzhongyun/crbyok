import type { ChatLibrary } from "../state/library";
import { SessionMenu, type Organize } from "../components/SessionMenu";
import type { PathReference } from "../bridge";
import { useDraft, draftImages } from "../state/drafts";
import { canKeep, canUndo, describeUndo } from "@crbyok/remote-ui";
import { useEffect, useMemo, useRef, useState } from "react";
import type {
  AgentMode,
  LinkFileChange,
  LinkImageAttachment,
  LinkModelOption,
  LinkModelParams,
  LinkPendingInteraction,
  LinkSessionItem,
  LinkSessionSummary,
  LinkSkill,
  SessionView,
} from "../bridge";
import { ActivityGroup, type ActivityItem } from "../components/ActivityGroup";
import { AllChangesScreen } from "../components/AllChangesScreen";
import { ContextRing, formatParamChip } from "@crbyok/remote-ui";
import { InChatFilesSheet } from "../components/InChatFilesSheet";
import { MarkdownBody } from "../components/MarkdownBody";
import { modeBadgeMeta, ModePickerSheet, normalizeAgentMode } from "../components/ModePickerSheet";
import { ModelParamSheet } from "../components/ModelParamSheet";
import { SlashSkillMenu } from "../components/SlashSkillMenu";
import type { EffectiveLang, Strings } from "../i18n/strings";
import type { ChatSurface, MobilePreferences } from "../state/preferences";
import { formatTurnMetrics, workspaceDisplayName } from "../utils/format";
import { isSpeechSupported, speakText, stopSpeaking } from "../utils/speech";

interface PendingImage extends LinkImageAttachment {
  id: string;
  previewUrl: string;
}

const MAX_ATTACH_IMAGES = 4;
const MAX_IMAGE_DIM = 1280;
const MAX_ENCODED_B64_CHARS = 615_000; // ~450 KiB raw binary

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") resolve(reader.result);
      else reject(new Error("Failed to read image file"));
    };
    reader.onerror = () => reject(new Error("Failed to read image file"));
    reader.readAsDataURL(file);
  });
}

async function encodeImageFile(file: File): Promise<PendingImage> {
  const sourceDataUrl = await readFileAsDataUrl(file);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("Failed to decode image"));
      el.src = sourceDataUrl;
    });
    const scale = Math.min(1, MAX_IMAGE_DIM / Math.max(img.naturalWidth || 1, img.naturalHeight || 1));
    const width = Math.max(1, Math.round((img.naturalWidth || 1) * scale));
    const height = Math.max(1, Math.round((img.naturalHeight || 1) * scale));
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("Canvas unavailable");
    ctx.drawImage(img, 0, 0, width, height);

    let mimeType = "image/jpeg";
    let dataUrl = "";
    if (file.type === "image/png" && width * height <= 420_000) {
      const pngUrl = canvas.toDataURL("image/png");
      const pngB64 = pngUrl.slice(pngUrl.indexOf(",") + 1);
      if (pngB64.length <= 420_000) {
        mimeType = "image/png";
        dataUrl = pngUrl;
      }
    }
    if (!dataUrl) {
      for (const quality of [0.82, 0.68, 0.54]) {
        const candidate = canvas.toDataURL("image/jpeg", quality);
        dataUrl = candidate;
        const b64Len = candidate.length - (candidate.indexOf(",") + 1);
        if (b64Len <= MAX_ENCODED_B64_CHARS) break;
      }
    }
    const comma = dataUrl.indexOf(",");
    const dataB64 = comma >= 0 ? dataUrl.slice(comma + 1) : dataUrl;
    return {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
      mime_type: mimeType,
      data_b64: dataB64,
      width,
      height,
      previewUrl: dataUrl,
    };
  } catch {
    // Fallback if canvas fails on an unusual image format while FileReader succeeded.
    const comma = sourceDataUrl.indexOf(",");
    const header = comma >= 0 ? sourceDataUrl.slice(0, comma) : "";
    const mimeMatch = header.match(/^data:(image\/[a-zA-Z0-9.+-]+);base64$/);
    if (!mimeMatch) {
      throw new Error("Unsupported image format");
    }
    const dataB64 = sourceDataUrl.slice(comma + 1);
    if (dataB64.length > 3 * 1024 * 1024) {
      throw new Error("Image is too large");
    }
    return {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
      mime_type: mimeMatch[1],
      data_b64: dataB64,
      previewUrl: sourceDataUrl,
    };
  }
}

interface ChatScreenProps {
  creating: boolean;
  preferredRoot?: string | null;
  taskPanel: React.ReactNode;
  library: ChatLibrary;
  organize: Organize;

  draftKey: string;
  readOnly: boolean;
  readOnlyReason: string;
  uncertain: boolean;
  session: LinkSessionSummary | null;
  sessionId: string;
  view: SessionView | null;
  models: LinkModelOption[];
  skills: LinkSkill[];
  selectedModel: string;
  onSelectModel: (id: string) => void;
  modelParams: LinkModelParams;
  onUpdateModelParams: (next: LinkModelParams) => void;
  surface: ChatSurface;
  onChangeSurface: (next: ChatSurface) => void;
  autoKeepChanges: boolean;
  onToggleAutoKeep: (next: boolean) => void;
  reconnecting: boolean;
  offlineMode: boolean;
  onReconnectNow: () => void;
  prefs: MobilePreferences;
  lang: EffectiveLang;
  strings: Strings;
  busy: boolean;
  loading: boolean;
  onBack: () => void;
  onSend: (
    text: string,
    mode: AgentMode,
    modelId?: string,
    images?: LinkImageAttachment[],
    references?: PathReference[],
  ) => Promise<boolean>;
  onCancelQueued: (turnId: string) => Promise<void>;
  onStop: () => Promise<void>;
  onLoadEarlier: () => Promise<void>;
  onKeepChanges: (files: LinkFileChange[], automaticTurn?: string) => Promise<void>;
  onUndoChanges: (files: LinkFileChange[]) => Promise<void>;
  onOpenInIde: (workspace: string, path?: string) => Promise<void>;
  onAnswerInteraction: (
    interactionId: string,
    verdict:
      | { kind: "approve" }
      | { kind: "reject"; reason?: string }
      | {
          kind: "answers";
          answers: Array<{
            question_id: string;
            selected_option_ids: string[];
            freeform_text: string;
          }>;
        },
  ) => Promise<void>;
  onOpenWorkspaceFiles: (workspacePath: string) => void;
  onError: (msg: string) => void;
}

type FeedEntry =
  | { kind: "activity"; id: string; items: ActivityItem[] }
  | { kind: "single"; item: Exclude<LinkSessionItem, ActivityItem> };

function groupFeedItems(items: LinkSessionItem[]): FeedEntry[] {
  const out: FeedEntry[] = [];
  let buf: ActivityItem[] = [];
  const flush = () => {
    if (buf.length > 0) {
      out.push({ kind: "activity", id: `act-${buf[0].id}`, items: buf });
      buf = [];
    }
  };
  for (const item of items) {
    if (item.kind === "thinking" || item.kind === "tool") {
      buf.push(item);
    } else {
      flush();
      out.push({ kind: "single", item });
    }
  }
  flush();
  return out;
}

export function ChatScreen({
  library,
  creating,
  organize,
  taskPanel,
  preferredRoot,
  session,
  sessionId,
  view,
  models,
  skills,
  selectedModel,
  onSelectModel,
  modelParams,
  onUpdateModelParams,
  surface,
  onChangeSurface,
  autoKeepChanges,
  onToggleAutoKeep,
  reconnecting,
  offlineMode,
  onReconnectNow,
  prefs,
  lang,
  strings,
  busy: transmitting,
  draftKey,
  readOnly,
  readOnlyReason,
  uncertain,
  loading,
  onBack,
  onSend,
  onCancelQueued,
  onStop,
  onLoadEarlier,
  onKeepChanges,
  onUndoChanges,
  onOpenInIde,
  onAnswerInteraction,
  onOpenWorkspaceFiles,
  onError,
}: ChatScreenProps) {
  const busy = transmitting || readOnly;
  const draftLocked = transmitting || uncertain;
  const reviewPending = !!(
    (view && view.state !== "idle") ||
    session?.tasks?.length ||
    session?.pending_approvals ||
    view?.queued_turns?.length ||
    view?.pending_interactions.length
  );
  const reviewBlocked = busy || reviewPending || !view;
  const { draft, setDraft } = useDraft(draftKey);
  const [pendingImages, setPendingImages] = useState<PendingImage[]>(
    () => draftImages.get(draftKey) ?? [],
  );
  const [leave, setLeave] = useState(false);
  useEffect(() => {
    if (pendingImages.length) draftImages.set(draftKey, pendingImages);
    else draftImages.delete(draftKey);
  }, [pendingImages, draftKey]);
  const [lightboxSrc, setLightboxSrc] = useState<string | null>(null);
  const [showAttachSheet, setShowAttachSheet] = useState(false);
  const [modeOverride, setModeOverride] = useState<AgentMode | null>(null);
  const [showModelSheet, setShowModelSheet] = useState(false);
  const [showModeSheet, setShowModeSheet] = useState(false);
  const [showMoreMenu, setShowMoreMenu] = useState(false);
  const [showAllChanges, setShowAllChanges] = useState(false);
  const [filesSheet, setFilesSheet] = useState<{
    open: boolean;
    tab: "changes" | "files";
    filePath: string | null;
    mentionMode: boolean;
  }>({ open: false, tab: "changes", filePath: null, mentionMode: false });
  const [confirmUndoStrip, setConfirmUndoStrip] = useState<LinkFileChange[] | null>(null);
  useEffect(() => {
    if (readOnly) setConfirmUndoStrip(null);
  }, [readOnly]);
  const [showScrollBottom, setShowScrollBottom] = useState(false);
  const [rawMap, setRawMap] = useState<Record<string, boolean>>({});
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [speakingId, setSpeakingId] = useState<string | null>(null);
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const seenQuestions = useRef<LinkPendingInteraction[]>([]);
  const [expiredText, setExpiredText] = useState("");
  useEffect(() => {
    if (readOnly || !view) return;
    const old = seenQuestions.current.filter(
      (previous) => !view.pending_interactions.some((i) => i.interaction_id === previous.interaction_id),
    );
    seenQuestions.current = view.pending_interactions;
    const text = old
      .flatMap((i) => [
        answers[i.interaction_id],
        ...i.questions.map((q) => answers[JSON.stringify([i.interaction_id, q.id])]),
      ])
      .filter(Boolean)
      .join("\n");
    if (text) setExpiredText(text);
  }, [view, readOnly, answers]);
  const [answerSelections, setAnswerSelections] = useState<Record<string, string[]>>({});
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const composerInputRef = useRef<HTMLTextAreaElement | null>(null);
  const imageInputRef = useRef<HTMLInputElement | null>(null);
  const prevLenRef = useRef<number>(0);
  const prevTailLenRef = useRef<number>(0);
  const beforeTurn = useRef<{
    previous: Set<string>;
    tools: Set<string>;
    turn?: string;
    settling?: boolean;
  } | null>(null);
  const earlierAnchor = useRef<number | null>(null);
  const [paging, setPaging] = useState(false);
  const loadPrevious = async () => {
    const el = scrollRef.current;
    if (!el || paging || busy) return;
    earlierAnchor.current = el.scrollHeight - el.scrollTop;
    setPaging(true);
    try {
      await onLoadEarlier();
    } finally {
      setPaging(false);
    }
  };

  const items = view?.items ?? [];
  const fileChanges = view?.file_changes ?? [];
  const queuedTurns = view?.queued_turns ?? [];
  const isRunning = view?.state === "running";
  const roots = session?.workspace_paths?.length
    ? session.workspace_paths
    : session?.workspace_path
      ? [session.workspace_path]
      : [];
  const workspace = preferredRoot && roots.includes(preferredRoot) ? preferredRoot : (roots[0] ?? null);
  const [references, setReferences] = useState<PathReference[]>(() => {
    try {
      const value = JSON.parse(localStorage.getItem(draftKey + ".paths") ?? "[]");
      return Array.isArray(value) ? value : [];
    } catch {
      return [];
    }
  });
  useEffect(() => {
    if (references.length) localStorage.setItem(draftKey + ".paths", JSON.stringify(references));
    else localStorage.removeItem(draftKey + ".paths");
  }, [references, draftKey]);
  const lastItem = items[items.length - 1];
  const tailTextLen = lastItem
    ? lastItem.kind === "tool"
      ? lastItem.output.length
      : lastItem.text.length
    : 0;
  const showPlanningIndicator =
    isRunning &&
    (view?.pending_interactions?.length ?? 0) === 0 &&
    (!lastItem ||
      lastItem.kind === "user" ||
      lastItem.kind === "notice" ||
      (lastItem.kind === "thinking" && Boolean(lastItem.duration_ms)) ||
      (lastItem.kind === "tool" && lastItem.status !== "running"));

  // Only auto-keep new paths from a single continuously observed turn.
  useEffect(() => {
    if (!autoKeepChanges || readOnly || !view) {
      beforeTurn.current = null;
      return;
    }
    const prior = beforeTurn.current;
    if (view.state !== "idle") {
      if (
        !prior ||
        prior.settling ||
        !view.active_turn_id ||
        (prior.turn && prior.turn !== view.active_turn_id)
      )
        beforeTurn.current = null;
      else prior.turn = view.active_turn_id;
      return;
    }
    if (prior?.turn && session?.last_outcome !== "interrupted" && session?.last_outcome !== "failed") {
      prior.settling = true;
      const edited = items.flatMap((item) =>
        item.kind === "tool" &&
        item.name === "edit_file" &&
        item.status === "completed" &&
        item.file_path &&
        !prior.tools.has(item.id)
          ? [item.file_path]
          : [],
      );
      const fresh = fileChanges.filter(
        (f) =>
          !prior.previous.has(f.path) &&
          f.matches_cursor &&
          (edited.includes(f.path) || edited.includes(workspace + "/" + f.path)),
      );
      if (
        session?.last_outcome !== "completed" ||
        session.completed_turn_id !== prior.turn ||
        reviewBlocked ||
        !canUndo(fileChanges) ||
        !fresh.length
      )
        return;
      beforeTurn.current = null;
      void onKeepChanges(fresh, prior.turn);
    }
    beforeTurn.current = {
      previous: new Set(fileChanges.map((f) => f.path)),
      tools: new Set(items.map((i) => i.id)),
    };
  }, [
    autoKeepChanges,
    readOnly,
    view,
    fileChanges,
    busy,
    onKeepChanges,
    session?.last_outcome,
    session?.completed_turn_id,
    reviewBlocked,
    items,
    workspace,
  ]);

  const activeMode: AgentMode = modeOverride ?? normalizeAgentMode(view?.mode);
  const modeMeta = modeBadgeMeta(activeMode, strings);

  // Auto-scroll to bottom when opening, receiving new tail messages, or streaming deltas.
  useEffect(() => {
    const el = scrollRef.current;
    if (!el || surface !== "agent") return;
    if (earlierAnchor.current !== null) {
      if (paging) return;
      el.scrollTop = el.scrollHeight - earlierAnchor.current;
      earlierAnchor.current = null;
    } else if (prevLenRef.current === 0 && items.length > 0) {
      el.scrollTop = el.scrollHeight;
      setShowScrollBottom(false);
    } else if (
      items.length > prevLenRef.current ||
      tailTextLen > prevTailLenRef.current ||
      showPlanningIndicator
    ) {
      const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 180;
      if (nearBottom) {
        el.scrollTop = el.scrollHeight;
        setShowScrollBottom(false);
      }
    }
    prevLenRef.current = items.length;
    prevTailLenRef.current = tailTextLen;
  }, [paging, items.length, tailTextLen, showPlanningIndicator, sessionId, surface]);

  useEffect(() => {
    return () => stopSpeaking();
  }, [sessionId]);

  const feedEntries = useMemo(() => groupFeedItems(items), [items]);

  // Collect all filenames mentioned by file_changes or file tools so Markdown can linkify them.
  const knownFiles = useMemo(() => {
    const set = new Set<string>();
    for (const fc of fileChanges) set.add(fc.path);
    for (const item of items) {
      if (item.kind === "tool") {
        const p =
          item.file_path ||
          (item.name === "edit_file" || item.name === "read_file" ? item.output.trim() : "");
        if (p && !p.includes("\n")) set.add(p);
      }
    }
    return Array.from(set);
  }, [fileChanges, items]);

  const sessionClient = session?.client || "cursor";
  const activeModelId = selectedModel || session?.model_id || "";

  const activeModelObj = useMemo(
    () => models.find((m) => m.id === activeModelId) ?? null,
    [models, activeModelId],
  );

  const currentModelLabel = useMemo(() => {
    if (activeModelObj) return activeModelObj.label;
    if (activeModelId) return activeModelId.split("/").pop() || activeModelId;
    return strings.defaultModel;
  }, [activeModelId, activeModelObj, strings.defaultModel]);

  const paramSummary = useMemo(
    () => formatParamChip(modelParams, activeModelObj),
    [modelParams, activeModelObj],
  );

  const totalAdded = useMemo(
    () => fileChanges.reduce((acc, f) => acc + f.added_lines, 0),
    [fileChanges],
  );
  const totalRemoved = useMemo(
    () => fileChanges.reduce((acc, f) => acc + f.removed_lines, 0),
    [fileChanges],
  );

  const title = session?.title || `Cursor · ${sessionId.slice(0, 8)}`;
  const wsSubtitle = workspace
    ? workspaceDisplayName(workspace) + (roots.length > 1 ? " +" + (roots.length - 1) : "")
    : "Cursor";

  const scrollToBottomSmooth = () => {
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
    setShowScrollBottom(false);
  };

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const distFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    setShowScrollBottom(distFromBottom > 160);
  };

  const slashMatch = useMemo(() => draft.match(/(?:^|\s)\/([a-zA-Z0-9_-]*)$/), [draft]);
  const slashQuery = slashMatch ? slashMatch[1] : null;

  // Map each assistant item id -> nearest preceding user prompt text for 1-tap retry.
  const precedingUserByAssistantId = useMemo(() => {
    const map = new Map<string, string>();
    let lastUserText = "";
    for (const item of items) {
      if (item.kind === "user" && item.text.trim()) {
        lastUserText = item.text;
      } else if (item.kind === "assistant" && lastUserText) {
        map.set(item.id, lastUserText);
      }
    }
    return map;
  }, [items]);

  const handlePickImages = async (files: File[]) => {
    if (files.length === 0) return;
    const room = MAX_ATTACH_IMAGES - pendingImages.length;
    if (room <= 0) return;
    const picked = files.slice(0, room);
    try {
      const encoded = await Promise.all(picked.map(encodeImageFile));
      setPendingImages((prev) => [...prev, ...encoded].slice(0, MAX_ATTACH_IMAGES));
    } catch (e) {
      onError(String(e));
    }
  };

  const handleSelectSkill = (skill: LinkSkill) => {
    setDraft((prev) =>
      prev.replace(/(?:^|\s)\/[a-zA-Z0-9_-]*$/, (m) => {
        const lead = /^\s/.test(m) ? m[0] : "";
        return `${lead}/${skill.name} `;
      }),
    );
    composerInputRef.current?.focus();
  };

  const canSend =
    (draft.trim().length > 0 || pendingImages.length > 0 || references.length > 0) &&
    !busy &&
    !offlineMode &&
    !uncertain;

  const handleSend = async () => {
    const text = draft.trim();
    if (!canSend) return;
    const imgsToSend: LinkImageAttachment[] | undefined =
      pendingImages.length > 0
        ? pendingImages.map(({ mime_type, data_b64, width, height }) => ({
            mime_type,
            data_b64,
            width,
            height,
          }))
        : undefined;
    if (surface === "ide") {
      onChangeSurface("agent");
    }
    const ok = await onSend(text, activeMode, selectedModel || undefined, imgsToSend, references);
    if (!ok) return;
    setDraft("");
    setReferences([]);
    setPendingImages([]);
    window.setTimeout(() => {
      if (scrollRef.current) {
        scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
        setShowScrollBottom(false);
      }
    }, 60);
  };

  const handleReuseInInput = (text: string) => {
    setDraft(text);
    composerInputRef.current?.focus();
  };

  const handleInsertMention = (root: string, path: string) => {
    if (references.length >= 16) {
      onError(strings.refLimit);
      return;
    }
    setReferences((prev) =>
      prev.some((p) => p.workspace === root && p.path === path)
        ? prev
        : [...prev, { workspace: root, path }],
    );
    if (surface === "ide") onChangeSurface("agent");
  };

  const handleCopy = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      window.setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 1500);
    } catch {
      // Ignore clipboard error
    }
  };

  const handleSpeak = (id: string, text: string) => {
    if (speakingId === id) {
      stopSpeaking();
      setSpeakingId(null);
      return;
    }
    setSpeakingId(id);
    const ok = speakText(text, {
      rate: prefs.speechRate,
      voiceUri: prefs.speechVoiceUri || undefined,
      lang: lang === "en" ? "en-US" : "zh-CN",
      onEnd: () => setSpeakingId((cur) => (cur === id ? null : cur)),
    });
    if (!ok) setSpeakingId(null);
  };

  const openFileDrawer = (
    tab: "changes" | "files",
    filePath: string | null = null,
    mentionMode = false,
  ) => {
    setFilesSheet({ open: true, tab, filePath, mentionMode });
  };

  const handleOpenFileInline = (rawPath: string, preferChanges = false) => {
    if (!workspace) return;
    openFileDrawer(preferChanges ? "changes" : "files", rawPath, false);
  };

  if (showAllChanges) {
    return (
      <>
        <AllChangesScreen
          key={view?.serial}
          fileChanges={fileChanges}
          autoKeep={autoKeepChanges}
          busy={reviewBlocked}
          reviewPending={reviewPending}
          strings={strings}
          onBack={() => setShowAllChanges(false)}
          onToggleAutoKeep={onToggleAutoKeep}
          onKeep={onKeepChanges}
          onUndo={onUndoChanges}
          onOpenFile={(path) => {
            setShowAllChanges(false);
            openFileDrawer("files", path, false);
          }}
        />
      </>
    );
  }

  const renderInteraction = (interaction: LinkPendingInteraction) => {
    const iid = interaction.interaction_id;
    const locked =
      busy ||
      view?.state !== "awaiting_input" ||
      Boolean(view?.active_turn_id && view.active_turn_id !== interaction.turn_id);
    const index = (qid: string) => JSON.stringify([iid, qid]);
    const titles: Record<string, string> = {
      exec_shell: strings.approveShell,
      exec_shell_unsandboxed: strings.approveShellDirect,
      exec_read: strings.approveRead,
      exec_write: strings.approveWrite,
      exec_delete: strings.approveDelete,
    };
    const operation = titles[interaction.kind];
    if (interaction.kind === "desktop" || !interaction.turn_id) {
      return (
        <div className="approval-card" key={iid} id={"approval-" + iid}>
          <div className="approval-title">{interaction.title}</div>
          {interaction.detail && <div className="approval-detail">{interaction.detail}</div>}
          <p>{strings.reviewOnDesktop}</p>
        </div>
      );
    }
    if (interaction.questions.length === 0) {
      return (
        <div key={iid} id={"approval-" + iid} className="approval-card">
          <div className="approval-title">{operation ?? interaction.title}</div>
          {interaction.detail && <div className="approval-detail">{interaction.detail}</div>}
          <input
            className="answer-input"
            placeholder={strings.rejectReason}
            value={answers[iid] ?? ""}
            onChange={(e) => setAnswers({ ...answers, [iid]: e.target.value })}
          />
          <div className="approval-actions">
            <button
              type="button"
              className="primary-btn"
              disabled={locked}
              onClick={() => void onAnswerInteraction(interaction.interaction_id, { kind: "approve" })}
            >
              {operation ? strings.allowOnce : strings.approve}
            </button>
            <button
              type="button"
              className="secondary-btn"
              disabled={locked}
              onClick={() =>
                void onAnswerInteraction(interaction.interaction_id, {
                  kind: "reject",
                  reason: answers[iid]?.trim() || undefined,
                })
              }
            >
              {strings.reject}
            </button>
          </div>
        </div>
      );
    }

    return (
      <div key={iid} id={"approval-" + iid} className="approval-card">
        <div className="approval-title">{interaction.title}</div>
        {interaction.questions.map((q) => {
          const picked = answerSelections[index(q.id)] ?? [];
          return (
            <div key={q.id} className="question-block">
              <div className="question-prompt">{q.prompt}</div>
              <div className="question-options">
                {q.options.map((opt) => {
                  const active = picked.includes(opt.id);
                  return (
                    <button
                      disabled={locked}
                      key={opt.id}
                      type="button"
                      className={`option-chip ${active ? "is-active" : ""}`}
                      onClick={() => {
                        setAnswerSelections((prev) => {
                          const cur = prev[index(q.id)] ?? [];
                          if (q.allow_multiple) {
                            return {
                              ...prev,
                              [index(q.id)]: cur.includes(opt.id)
                                ? cur.filter((x) => x !== opt.id)
                                : [...cur, opt.id],
                            };
                          }
                          return { ...prev, [index(q.id)]: [opt.id] };
                        });
                      }}
                    >
                      {opt.label}
                    </button>
                  );
                })}
              </div>
              <input
                className="answer-input"
                placeholder={strings.freeAnswer}
                value={answers[index(q.id)] ?? ""}
                onChange={(e) => setAnswers({ ...answers, [index(q.id)]: e.target.value })}
              />
            </div>
          );
        })}
        <div className="approval-actions">
          <button
            type="button"
            className="primary-btn"
            disabled={
              locked ||
              interaction.questions.some(
                (q) => !answerSelections[index(q.id)]?.length && !answers[index(q.id)]?.trim(),
              )
            }
            onClick={() =>
              void onAnswerInteraction(interaction.interaction_id, {
                kind: "answers",
                answers: interaction.questions.map((q) => ({
                  question_id: q.id,
                  selected_option_ids: answerSelections[index(q.id)] ?? [],
                  freeform_text: answers[index(q.id)]?.trim() ?? "",
                })),
              })
            }
          >
            {strings.submitAnswers}
          </button>
        </div>
      </div>
    );
  };

  return (
    <div className="screen chat-screen">
      {/* Uncluttered BaoCode-style 2-icon top bar so title stays centered */}
      <header className="nav-bar chat-nav-bar">
        <div className="nav-left-group">
          <button
            type="button"
            className="nav-icon-btn"
            onClick={() => (pendingImages.length ? setLeave(true) : onBack())}
            aria-label="Back"
          >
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
        </div>

        <div className="nav-title-stack">
          <div className="nav-title">{title}</div>
          <div className="nav-subtitle">{surface === "ide" ? `${wsSubtitle} · IDE` : wsSubtitle}</div>
        </div>

        <div className="nav-right-group">
          {workspace && (
            <button
              type="button"
              className={`nav-surface-pill ${surface === "ide" ? "is-active" : ""}`}
              aria-label={surface === "ide" ? strings.switchToAgent : strings.switchToIde}
              title={surface === "ide" ? strings.switchToAgent : strings.switchToIde}
              onClick={() => onChangeSurface(surface === "ide" ? "agent" : "ide")}
            >
              {surface === "ide" ? (
                <span>{strings.chatPillLabel}</span>
              ) : (
                <>
                  <svg
                    viewBox="0 0 24 24"
                    width="15"
                    height="15"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  >
                    <rect x="2" y="3" width="20" height="14" rx="2" />
                    <line x1="8" y1="21" x2="16" y2="21" />
                    <line x1="12" y1="17" x2="12" y2="21" />
                  </svg>
                  <span>{strings.idePillLabel}</span>
                  {fileChanges.length > 0 && (
                    <span className="nav-pill-count">{fileChanges.length}</span>
                  )}
                </>
              )}
            </button>
          )}

          <button
            type="button"
            className="nav-icon-btn"
            aria-label="More"
            onClick={() => setShowMoreMenu(true)}
          >
            <svg viewBox="0 0 24 24" width="20" height="20" fill="currentColor">
              <circle cx="5" cy="12" r="1.8" />
              <circle cx="12" cy="12" r="1.8" />
              <circle cx="19" cy="12" r="1.8" />
            </svg>
          </button>
        </div>
      </header>

      {leave && (
        <div role="dialog" className="sheet-backdrop">
          <div className="sheet padded-card">
            <p>{strings.keepImages}</p>
            <div className="approval-actions">
              <button
                className="secondary-btn"
                onClick={() => {
                  draftImages.delete(draftKey);
                  onBack();
                }}
              >
                {strings.discard}
              </button>
              <button className="primary-btn" onClick={onBack}>
                {strings.keep}
              </button>
            </div>
          </div>
        </div>
      )}
      {(reconnecting || offlineMode || readOnly) && (
        <div className={`conn-banner ${offlineMode && !reconnecting ? "is-offline" : ""}`}>
          <span className="conn-banner-text">
            {reconnecting
              ? strings.reconnectingBanner
              : offlineMode
                ? strings.offlineCacheBanner
                : readOnlyReason}
            {view?.synced_ms
              ? " · " + strings.cacheTime + " " + new Date(view.synced_ms).toLocaleString()
              : ""}
          </span>
          <button
            type="button"
            className="conn-banner-btn"
            disabled={transmitting}
            onClick={onReconnectNow}
          >
            {strings.retryNow}
          </button>
        </div>
      )}

      {surface !== "ide" && taskPanel}
      <div className="chat-main-wrap">
        {surface === "ide" ? (
          <div className="ide-surface-pane">
            <InChatFilesSheet
              mode="inline"
              roots={roots}
              open
              initialTab={fileChanges.length > 0 ? "changes" : "files"}
              workspace={workspace}
              fileChanges={fileChanges}
              busy={reviewBlocked}
              reviewPending={reviewPending}
              strings={strings}
              onKeep={onKeepChanges}
              onUndo={onUndoChanges}
              onOpenInIde={onOpenInIde}
              onPickMention={handleInsertMention}
              onError={onError}
            />
          </div>
        ) : (
          <div className="chat-scroll" ref={scrollRef} onScroll={handleScroll}>
            {view?.earlier && (
              <div className="earlier-wrap">
                <button
                  type="button"
                  className="pill-btn"
                  disabled={busy || paging}
                  onClick={() => void loadPrevious()}
                >
                  ↑ {strings.loadEarlier}
                </button>
              </div>
            )}

            {loading && items.length === 0 && (
              <div className="empty-inline">{strings.loadingHistory}</div>
            )}

            <div className="chat-feed">
              {feedEntries.map((entry, entryIdx) => {
                const isLastEntry = entryIdx === feedEntries.length - 1;
                if (entry.kind === "activity") {
                  return (
                    <ActivityGroup
                      key={entry.id}
                      items={entry.items}
                      workspace={workspace}
                      fileChanges={fileChanges}
                      isLive={isRunning && isLastEntry}
                      lang={lang}
                      strings={strings}
                      onOpenFile={handleOpenFileInline}
                    />
                  );
                }

                const item = entry.item;
                if (item.kind === "user") {
                  const imgs = item.images ?? [];
                  return (
                    <div key={item.id} className="msg-user-row">
                      <div className="msg-user-col">
                        {imgs.length > 0 && (
                          <div className="user-images-grid">
                            {imgs.map((img, idx) => {
                              const src = `data:${img.mime_type};base64,${img.data_b64}`;
                              return (
                                <button
                                  key={idx}
                                  type="button"
                                  className="user-image-thumb-btn"
                                  onClick={() => setLightboxSrc(src)}
                                >
                                  <img className="user-image-thumb" src={src} alt="" />
                                </button>
                              );
                            })}
                          </div>
                        )}
                        {item.text && <div className="msg-user-bubble">{item.text}</div>}
                        {item.text && !offlineMode && (
                          <button
                            type="button"
                            className="msg-user-edit-btn"
                            disabled={draftLocked || !!draft}
                            onClick={() => handleReuseInInput(item.text)}
                          >
                            {strings.reusePrompt}
                          </button>
                        )}
                      </div>
                    </div>
                  );
                }

                if (item.kind === "notice") {
                  return (
                    <div key={item.id} className="msg-notice">
                      {item.text}
                    </div>
                  );
                }

                const isRaw = Boolean(rawMap[item.id]);
                const metrics = formatTurnMetrics(item.metrics, lang);
                const isStreamingAssistant = isRunning && isLastEntry;
                return (
                  <article key={item.id} className="msg-assistant">
                    <MarkdownBody
                      text={item.text}
                      raw={isRaw}
                      strings={strings}
                      knownFiles={knownFiles}
                      onOpenFile={workspace ? (p) => handleOpenFileInline(p, false) : undefined}
                    />
                    {isStreamingAssistant && (
                      <div className="stream-live-dot-row" aria-live="polite">
                        <span className="stream-live-dot" />
                      </div>
                    )}
                    <div className="msg-actions">
                      <button
                        type="button"
                        className="msg-act-btn"
                        title={strings.copy}
                        onClick={() => void handleCopy(item.id, item.text)}
                      >
                        {copiedId === item.id ? (
                          <span className="act-label">{strings.copied}</span>
                        ) : (
                          <svg
                            viewBox="0 0 24 24"
                            width="16"
                            height="16"
                            fill="none"
                            stroke="currentColor"
                            strokeWidth="1.9"
                            strokeLinecap="round"
                            strokeLinejoin="round"
                          >
                            <rect x="9" y="9" width="13" height="13" rx="2" />
                            <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
                          </svg>
                        )}
                      </button>
                      <button
                        type="button"
                        className={`msg-act-btn ${isRaw ? "is-accent" : ""}`}
                        title={isRaw ? strings.rendered : strings.raw}
                        onClick={() => setRawMap((prev) => ({ ...prev, [item.id]: !prev[item.id] }))}
                      >
                        <svg
                          viewBox="0 0 24 24"
                          width="16"
                          height="16"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="1.9"
                          strokeLinecap="round"
                          strokeLinejoin="round"
                        >
                          <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
                          <polyline points="14 2 14 8 20 8" />
                          <line x1="8" y1="13" x2="16" y2="13" />
                          <line x1="8" y1="17" x2="13" y2="17" />
                        </svg>
                      </button>
                      {isSpeechSupported() && (prefs.speechEnabled || speakingId === item.id) && (
                        <button
                          type="button"
                          className={`msg-act-btn ${speakingId === item.id ? "is-accent" : ""}`}
                          title={speakingId === item.id ? strings.stopSpeak : strings.speak}
                          onClick={() => handleSpeak(item.id, item.text)}
                        >
                          <svg
                            viewBox="0 0 24 24"
                            width="16"
                            height="16"
                            fill="none"
                            stroke="currentColor"
                            strokeWidth="1.9"
                            strokeLinecap="round"
                            strokeLinejoin="round"
                          >
                            <polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" />
                            <path d="M15.54 8.46a5 5 0 0 1 0 7.07" />
                          </svg>
                        </button>
                      )}
                      {precedingUserByAssistantId.get(item.id) && !offlineMode && !isRunning && (
                        <button
                          type="button"
                          className="msg-act-btn"
                          title={strings.retryTurn}
                          disabled={
                            busy || uncertain || !!draft || !!pendingImages.length || !!references.length
                          }
                          onClick={() => {
                            const prompt = precedingUserByAssistantId.get(item.id);
                            if (prompt) {
                              void onSend(prompt, activeMode, selectedModel || undefined);
                            }
                          }}
                        >
                          <svg
                            viewBox="0 0 24 24"
                            width="15"
                            height="15"
                            fill="none"
                            stroke="currentColor"
                            strokeWidth="2"
                            strokeLinecap="round"
                            strokeLinejoin="round"
                          >
                            <polyline points="23 4 23 10 17 10" />
                            <path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10" />
                          </svg>
                        </button>
                      )}
                    </div>
                    {metrics && (
                      <div className="msg-metrics">
                        {metrics.duration && <span>◷ {metrics.duration}</span>}
                        {metrics.speed && <span>⚡ {metrics.speed}</span>}
                        {metrics.tokens && <span>{metrics.tokens}</span>}
                      </div>
                    )}
                  </article>
                );
              })}

              {showPlanningIndicator && (
                <div className="live-status-row" aria-live="polite">
                  <span className="shimmer-text">{strings.planningNextMoves}</span>
                </div>
              )}

              {expiredText && (
                <div className="approval-card">
                  <div className="approval-title">{strings.expired}</div>
                  <p className="approval-detail">{expiredText}</p>
                  <button className="pill-btn" onClick={() => setExpiredText("")}>
                    {strings.done}
                  </button>
                </div>
              )}
              {(view?.pending_interactions ?? []).map(renderInteraction)}
            </div>
          </div>
        )}

        {/* Floating scroll-to-bottom button (matches BaoCode) */}
        {surface === "agent" && showScrollBottom && (
          <button
            type="button"
            className="scroll-bottom-fab"
            aria-label={strings.scrollToBottom}
            onClick={scrollToBottomSmooth}
          >
            <svg
              viewBox="0 0 24 24"
              width="19"
              height="19"
              fill="none"
              stroke="currentColor"
              strokeWidth="2.2"
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <line x1="12" y1="5" x2="12" y2="19" />
              <polyline points="19 12 12 19 5 12" />
            </svg>
          </button>
        )}
      </div>

      {/* Bottom composer + floating changes capsule (strictly NO AI quick-suggestion chips) */}
      <footer className="composer-shell">
        {surface === "agent" && fileChanges.length > 0 && view?.state === "idle" && reviewPending && (
          <div className="muted-sm" role="status">
            {strings.reviewWait}
          </div>
        )}
        {surface === "agent" && fileChanges.length > 0 && (
          <div className="changes-capsule">
            {confirmUndoStrip ? (
              <div className="changes-confirm">
                <span className="changes-strip-warn">{describeUndo(confirmUndoStrip, strings)}</span>
                <div className="inline-actions">
                  <button
                    type="button"
                    className="capsule-text-btn"
                    onClick={() => setConfirmUndoStrip(null)}
                  >
                    {strings.cancel}
                  </button>
                  <button
                    type="button"
                    className="capsule-danger-btn"
                    disabled={reviewBlocked || !canUndo(fileChanges)}
                    onClick={() => {
                      setConfirmUndoStrip(null);
                      void onUndoChanges(confirmUndoStrip);
                    }}
                  >
                    {strings.confirmUndoBtn}
                  </button>
                </div>
              </div>
            ) : (
              <div className="changes-capsule-row">
                <button
                  type="button"
                  className="changes-capsule-summary"
                  onClick={() => setShowAllChanges(true)}
                >
                  <svg
                    className="capsule-folder-icon"
                    viewBox="0 0 24 20"
                    width="20"
                    height="17"
                    aria-hidden="true"
                  >
                    <path
                      d="M2 3.5A2 2 0 0 1 4 1.5h5.2l1.8 2.2H20a2 2 0 0 1 2 2V7H2V3.5z"
                      fill="#5fb4f6"
                    />
                    <rect x="1.5" y="5.5" width="21" height="13" rx="2.5" fill="#4da3f0" />
                  </svg>
                  <span className="capsule-count">
                    {fileChanges.length} {strings.fileCountUnit}
                  </span>
                  <span className="change-stats">
                    {totalAdded > 0 && <span className="stat-add">+{totalAdded}</span>}
                    {totalRemoved > 0 && <span className="stat-del">-{totalRemoved}</span>}
                  </span>
                </button>
                <div className="capsule-actions">
                  <button
                    type="button"
                    className="capsule-text-btn"
                    disabled={reviewBlocked || !canUndo(fileChanges)}
                    onClick={() => setConfirmUndoStrip(fileChanges)}
                  >
                    {strings.undoActionShort}
                  </button>
                  <button
                    type="button"
                    className="capsule-keep-btn"
                    disabled={reviewBlocked || !canKeep(fileChanges)}
                    onClick={() => void onKeepChanges(fileChanges)}
                  >
                    {strings.keep}
                  </button>
                </div>
              </div>
            )}
          </div>
        )}

        <input
          id="chat-image-picker"
          ref={imageInputRef}
          className="sr-only-file-input"
          type="file"
          accept="image/*"
          multiple
          onChange={async (e) => {
            const input = e.currentTarget;
            const picked = Array.from(input.files ?? []);
            setShowAttachSheet(false);
            try {
              await handlePickImages(picked);
            } finally {
              input.value = "";
            }
          }}
        />

        {queuedTurns.length > 0 && (
          <div className="queued-turns-bar">
            {queuedTurns.map((qt) => (
              <div key={qt.turn_id} className="queued-turn-row">
                <span className="queued-turn-badge">{strings.queuedTurnsLabel}</span>
                <span className="queued-turn-text">{qt.text}</span>
                <button
                  type="button"
                  className="queued-turn-cancel"
                  disabled={busy}
                  onClick={() => void onCancelQueued(qt.turn_id)}
                >
                  {strings.cancelQueue}
                </button>
              </div>
            ))}
          </div>
        )}

        <SlashSkillMenu
          query={draftLocked ? null : slashQuery}
          skills={skills}
          strings={strings}
          onSelect={handleSelectSkill}
        />

        {references.length > 0 && (
          <div className="path-chips">
            <small>{strings.pathOnly}</small>
            {references.map((ref, i) => (
              <button
                key={JSON.stringify(ref)}
                type="button"
                disabled={draftLocked}
                onClick={() => setReferences((list) => list.filter((_, j) => i !== j))}
              >
                @{ref.workspace}/{ref.path} ×
              </button>
            ))}
          </div>
        )}
        {pendingImages.length > 0 && (
          <div className="pending-images-strip">
            {pendingImages.map((img) => (
              <div key={img.id} className="pending-image-chip">
                <img src={img.previewUrl} alt="" />
                <button
                  type="button"
                  className="pending-image-remove"
                  disabled={draftLocked}
                  aria-label={strings.remove}
                  onClick={() => setPendingImages((prev) => prev.filter((item) => item.id !== img.id))}
                >
                  ×
                </button>
              </div>
            ))}
          </div>
        )}

        <div className="composer-pill">
          <button
            type="button"
            className="composer-attach"
            disabled={draftLocked}
            aria-label={strings.attachMenuTitle}
            onClick={() => setShowAttachSheet(true)}
          >
            +
          </button>
          <textarea
            ref={composerInputRef}
            className="composer-input"
            rows={1}
            disabled={draftLocked}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            placeholder={strings.sendPlaceholder}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void handleSend();
              }
            }}
          />
          {isRunning && (
            <button
              type="button"
              className="composer-send is-stop"
              disabled={busy || !view?.active_turn_id}
              aria-label={strings.stopGeneration}
              onClick={() => void onStop()}
            >
              <span className="stop-square" />
            </button>
          )}
          {(!isRunning || canSend) && (
            <button
              type="button"
              className="composer-send"
              disabled={!canSend}
              aria-label="Send"
              onClick={() => void handleSend()}
            >
              <svg
                viewBox="0 0 24 24"
                width="18"
                height="18"
                fill="none"
                stroke="currentColor"
                strokeWidth="2.3"
                strokeLinecap="round"
                strokeLinejoin="round"
              >
                <line x1="12" y1="19" x2="12" y2="5" />
                <polyline points="5 12 12 5 19 12" />
              </svg>
            </button>
          )}
        </div>

        <div className="composer-meta">
          <div className="composer-meta-left">
            <button
              type="button"
              className={`meta-mode-btn mode-pill-${activeMode}`}
              onClick={() => setShowModeSheet(true)}
            >
              <span>{modeMeta.icon}</span>
              <span>{modeMeta.label}</span>
              <span className="meta-caret">▾</span>
            </button>
            <button type="button" className="meta-model-btn" onClick={() => setShowModelSheet(true)}>
              <span className="meta-model-label">
                {selectedModel ? strings.override : strings.inherit}
                {activeModelId && " · " + currentModelLabel}
                {paramSummary && " · " + paramSummary}
              </span>
              <span className="meta-caret">▾</span>
            </button>
          </div>
          <ContextRing usage={view?.context_usage} />
        </div>
      </footer>

      <ModelParamSheet
        open={showModelSheet}
        onClose={() => setShowModelSheet(false)}
        models={models}
        sessionClient={sessionClient}
        activeModelId={activeModelId}
        modelParams={modelParams}
        strings={strings}
        onSelectModel={onSelectModel}
        onUpdateParams={onUpdateModelParams}
      />

      <ModePickerSheet
        open={showModeSheet}
        activeMode={activeMode}
        strings={strings}
        onSelect={(m) => setModeOverride(m)}
        onClose={() => setShowModeSheet(false)}
      />

      <InChatFilesSheet
        mode="sheet"
        roots={roots}
        open={filesSheet.open}
        key={view?.serial}
        initialTab={filesSheet.tab}
        initialFilePath={filesSheet.filePath}
        mentionMode={filesSheet.mentionMode}
        workspace={workspace}
        fileChanges={fileChanges}
        busy={reviewBlocked}
        reviewPending={reviewPending}
        strings={strings}
        onClose={() => setFilesSheet((prev) => ({ ...prev, open: false }))}
        onKeep={onKeepChanges}
        onUndo={onUndoChanges}
        onOpenInIde={onOpenInIde}
        onPickMention={handleInsertMention}
        onError={onError}
      />

      {showAttachSheet && (
        <div className="sheet-backdrop" onClick={() => setShowAttachSheet(false)}>
          <div className="sheet" onClick={(e) => e.stopPropagation()}>
            <div className="sheet-handle" />
            <div className="sheet-header">
              <strong>{strings.attachMenuTitle}</strong>
              <button type="button" className="icon-text-btn" onClick={() => setShowAttachSheet(false)}>
                {strings.cancel}
              </button>
            </div>
            <div className="sheet-list">
              <label htmlFor="chat-image-picker" className="sheet-row sheet-row-btn">
                <span>{strings.attachPhoto}</span>
                <span className="chevron">›</span>
              </label>
              {workspace && (
                <button
                  type="button"
                  className="sheet-row sheet-row-btn"
                  onClick={() => {
                    setShowAttachSheet(false);
                    openFileDrawer("files", null, true);
                  }}
                >
                  <span>{strings.attachFile}</span>
                  <span className="chevron">›</span>
                </button>
              )}
              {skills.length > 0 && (
                <button
                  type="button"
                  className="sheet-row sheet-row-btn"
                  onClick={() => {
                    setShowAttachSheet(false);
                    setDraft((prev) => {
                      const sep = prev.length > 0 && !/\s$/.test(prev) ? " " : "";
                      return `${prev}${sep}/`;
                    });
                    composerInputRef.current?.focus();
                  }}
                >
                  <span>{strings.attachSkill}</span>
                  <span className="chevron">›</span>
                </button>
              )}
            </div>
          </div>
        </div>
      )}

      {lightboxSrc && (
        <div className="image-lightbox" onClick={() => setLightboxSrc(null)}>
          <img src={lightboxSrc} alt="" />
        </div>
      )}

      {showMoreMenu && (
        <div className="sheet-backdrop" onClick={() => setShowMoreMenu(false)}>
          <div className="sheet" onClick={(e) => e.stopPropagation()}>
            <div className="sheet-handle" />
            <div className="sheet-list">
              {session && !creating && (
                <SessionMenu
                  key={view?.serial}
                  session={session}
                  strings={strings}
                  library={library}
                  busy={busy}
                  queued={queuedTurns.length > 0}
                  organize={organize}
                />
              )}
              {workspace && (
                <button
                  type="button"
                  className="sheet-row sheet-row-btn"
                  onClick={() => {
                    setShowMoreMenu(false);
                    onChangeSurface(surface === "ide" ? "agent" : "ide");
                  }}
                >
                  <span>{surface === "ide" ? strings.switchToAgent : strings.switchToIde}</span>
                </button>
              )}
              {workspace && (
                <button
                  type="button"
                  className="sheet-row sheet-row-btn"
                  onClick={() => {
                    setShowMoreMenu(false);
                    setShowAllChanges(true);
                  }}
                >
                  <span>
                    {strings.allChangesTitle}
                    {fileChanges.length > 0 ? ` (${fileChanges.length})` : ""}
                  </span>
                </button>
              )}
              {workspace && (
                <button
                  type="button"
                  className="sheet-row sheet-row-btn"
                  onClick={() => {
                    setShowMoreMenu(false);
                    openFileDrawer("files");
                  }}
                >
                  <span>{strings.inChatFiles}</span>
                </button>
              )}
              {workspace && (
                <button
                  type="button"
                  className="sheet-row sheet-row-btn"
                  disabled={busy}
                  onClick={() => {
                    setShowMoreMenu(false);
                    if (roots.length > 1) openFileDrawer("files");
                    else void onOpenInIde(workspace);
                  }}
                >
                  <span>{strings.openInCursorIde}</span>
                </button>
              )}
              {view?.earlier && (
                <button
                  type="button"
                  className="sheet-row sheet-row-btn"
                  disabled={busy || paging}
                  onClick={() => {
                    setShowMoreMenu(false);
                    void loadPrevious();
                  }}
                >
                  <span>{strings.loadEarlier}</span>
                </button>
              )}
              <button
                type="button"
                className="sheet-row sheet-row-btn"
                onClick={() => {
                  setShowMoreMenu(false);
                  if (scrollRef.current) scrollRef.current.scrollTop = 0;
                }}
              >
                <span>{strings.scrollToTop}</span>
              </button>
              {workspace && (
                <button
                  type="button"
                  className="sheet-row sheet-row-btn"
                  onClick={() => {
                    setShowMoreMenu(false);
                    if (roots.length > 1) openFileDrawer("files");
                    else onOpenWorkspaceFiles(workspace);
                  }}
                >
                  <span>{strings.openWorkspaceFiles}</span>
                </button>
              )}
              {isRunning && (
                <button
                  type="button"
                  className="sheet-row sheet-row-btn is-danger"
                  disabled={busy || !view?.active_turn_id}
                  onClick={() => {
                    setShowMoreMenu(false);
                    void onStop();
                  }}
                >
                  <span>{strings.stopGeneration}</span>
                </button>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
