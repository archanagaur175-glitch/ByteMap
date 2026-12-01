// Scan progress events (S1). Rust pushes these over a Tauri Channel from
// `run_scan_job` (src-tauri/src/commands.rs); the shapes below mirror that JSON.
//
// IMPORTANT: a Tauri Channel does not deliver a JSON string. Rust evals
// `__TAURI_INTERNALS__.runCallback(id, { message: <json>, index: n })`, and the
// `Channel` class hands `message` - the already-parsed object - to `onmessage`.
// Keep this parsing-free: `JSON.parse(event)` here costs the whole scan UI.

import type { Phase, Progress } from "./store";

/** Counters carried by both `progress` and `complete` (commands.rs). */
export interface ScanCounters {
  files: number;
  dirs: number;
  denied: number;
  elapsedMs: number;
}

/** One message from the scan Channel. */
export type ScanEvent =
  | ({ type: "progress" } & ScanCounters)
  | ({
      type: "complete";
      rootId: number | null;
      tier?: "walker" | "mft";
      fallbackReason?: string;
    } & ScanCounters)
  | { type: "cancelled" }
  | { type: "error"; message: string };

/** Store fields a scan event changes. */
export interface ScanPatch {
  phase: Phase;
  progress: Progress | null;
  rootId?: number | null;
  tailName?: string | null;
  error?: string | null;
}

export interface ScanUpdate {
  /** Store fields to set; empty for an event this build does not know. */
  patch: Partial<ScanPatch>;
  /** Root node to load now that the scan completed (null = nothing to open). */
  openRoot: number | null;
}

function counters(p: ScanCounters): Progress {
  return { files: p.files, dirs: p.dirs, denied: p.denied, elapsedMs: p.elapsedMs };
}

/** Maps one scan event onto the store fields it owns. */
export function applyScanEvent(event: ScanEvent): ScanUpdate {
  switch (event.type) {
    case "progress":
      return { patch: { phase: "scanning", progress: counters(event) }, openRoot: null };
    case "complete": {
      const rootId = event.rootId ?? null;
      return {
        patch: { phase: "done", progress: null, rootId, tailName: "root" },
        openRoot: rootId,
      };
    }
    case "cancelled":
      return { patch: { phase: "idle", progress: null }, openRoot: null };
    case "error":
      return { patch: { phase: "error", error: event.message, progress: null }, openRoot: null };
    default:
      // A newer backend event this build does not know: ignore it rather than
      // throwing inside the Channel callback.
      return { patch: {}, openRoot: null };
  }
}
