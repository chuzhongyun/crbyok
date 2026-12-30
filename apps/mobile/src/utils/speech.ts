export function isSpeechSupported(): boolean {
  return typeof window !== "undefined" && "speechSynthesis" in window;
}

export function listSpeechVoices(): SpeechSynthesisVoice[] {
  if (!isSpeechSupported()) return [];
  try {
    return window.speechSynthesis.getVoices();
  } catch {
    return [];
  }
}

export function stopSpeaking(): void {
  if (!isSpeechSupported()) return;
  try {
    window.speechSynthesis.cancel();
  } catch {
    // Ignore
  }
}

export function speakText(
  text: string,
  options: { rate?: number; voiceUri?: string; lang?: string; onEnd?: () => void } = {},
): boolean {
  if (!isSpeechSupported()) return false;
  const plain = stripMarkdownForSpeech(text);
  if (!plain) return false;
  try {
    window.speechSynthesis.cancel();
    const utter = new SpeechSynthesisUtterance(plain);
    utter.rate = options.rate ?? 1.0;
    utter.lang = options.lang ?? "zh-CN";
    if (options.voiceUri) {
      const voice = window.speechSynthesis
        .getVoices()
        .find((v) => v.voiceURI === options.voiceUri);
      if (voice) utter.voice = voice;
    }
    if (options.onEnd) {
      utter.onend = options.onEnd;
      utter.onerror = options.onEnd;
    }
    window.speechSynthesis.speak(utter);
    return true;
  } catch {
    return false;
  }
}

function stripMarkdownForSpeech(md: string): string {
  return md
    .replace(/```[\s\S]*?```/g, " 代码块 ")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, "")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/[#>*_~|-]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}
