import controls from "./Controls.module.scss";

const BYTE_UNITS = ["B", "KB", "MB", "GB", "TB"];

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < BYTE_UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${BYTE_UNITS[unit]}`;
}

export function ProgressBar({ value, label }: { value?: number | null; label?: string }) {
  const determinate = typeof value === "number" && Number.isFinite(value);
  const clamped = determinate ? Math.max(0, Math.min(100, value)) : undefined;
  return (
    <div
      className={controls.progressBar}
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={clamped}
    >
      <div
        className={determinate ? controls.progressFill : controls.progressIndeterminate}
        style={determinate ? { width: `${clamped}%` } : undefined}
      />
    </div>
  );
}
