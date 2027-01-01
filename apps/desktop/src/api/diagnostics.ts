import { controlApi, downloadControlV2Resource } from "./client";
import type { CaptureAction, DiagnosticsPreviewInput, DiagnosticsCancelAction } from "./generated";

// Explicit, ephemeral calls. Never cache notes or queue offline uploads.
export function diagnosticCapture(action?: CaptureAction) {
  return action ? controlApi.diagnosticsCaptureUpdate({ action }) : controlApi.diagnosticsCaptureGet();
}

export function downloadDiagnostics() {
  return downloadControlV2Resource("/diagnostics", "crbyok-diagnostics.zip");
}

export function previewDiagnostics(input: DiagnosticsPreviewInput) {
  return controlApi.diagnosticsPreview(input);
}

export function submitDiagnostics(preview_id: string, signal: AbortSignal) {
  return controlApi.diagnosticsUpload({ preview_id }, { signal });
}

export function cancelDiagnostics(preview_id: string, action: DiagnosticsCancelAction) {
  return controlApi.diagnosticsCancel({ preview_id, action });
}
