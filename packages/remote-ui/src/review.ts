import type { LinkFileChange } from "./types";
interface Strings {
  confirmUndoAll: string;
  keptBase: string;
  deleteCount: string;
  reviewWait: string;
  unavailableBase: string;
  keepOnly: string;
  truncatedDiff: string;
}

// A revision identifies the exact disk content the desktop was able to read.
export function canKeep(files: LinkFileChange[]) {
  return files.length > 0 && files.every((f) => !!f.revision);
}

export function canUndo(files: LinkFileChange[]) {
  return canKeep(files) && files.every((f) => f.restorable);
}

export function describeUndo(files: LinkFileChange[], s: Strings) {
  return [
    s.confirmUndoAll,
    ...files.map((f) => f.path + (f.kept_base ? " · " + s.keptBase : "")),
    s.deleteCount + " " + files.filter((f) => f.kind === "added").length,
  ].join("\n");
}

export function reviewNote(file: LinkFileChange, s: Strings, pending: boolean) {
  if (pending) return s.reviewWait;
  return [
    !file.revision ? s.unavailableBase : !file.restorable && s.keepOnly,
    file.restorable && file.kept_base && s.keptBase,
    file.diff.endsWith("…(truncated)") && s.truncatedDiff,
  ]
    .filter(Boolean)
    .join(" · ");
}
