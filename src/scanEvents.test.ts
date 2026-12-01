// S1 regression: the scan Channel must consume the event object Tauri
// actually delivers. tauri 2.12.5 evals
//   __TAURI_INTERNALS__.runCallback(id, { message: <json>, index: n })
// and the Channel class passes `message` - already parsed - to `onmessage`.
// v0.1.0 called JSON.parse() on it, which throws "[object Object]" inside the
// callback: every progress/complete/cancelled/error event was dropped and the
// window stayed on "Cancel" forever.

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { applyScanEvent } from "./scanEvents";
import type { ScanCounters, ScanEvent } from "./scanEvents";

const counters: ScanCounters = { files: 1234, dirs: 56, denied: 0, elapsedMs: 420 };

/** What the JS Channel hands to onmessage for one Rust `send`. */
function deliver(rustJson: string): unknown {
  const frame = JSON.parse(`{"message":${rustJson},"index":0}`) as { message: unknown };
  return frame.message;
}

describe("scan events arrive as objects", () => {
  it("delivers a parsed object, not a JSON string", () => {
    const event = deliver(JSON.stringify({ type: "progress", ...counters }));
    expect(typeof event).toBe("object");
    expect(typeof event).not.toBe("string");
  });

  it("rejects the v0.1.0 handling of that payload", () => {
    const event = deliver(JSON.stringify({ type: "progress", ...counters }));
    // This is what JSON.parse(object) did inside onmessage: the whole reason
    // no scan event ever reached the store.
    expect(() => JSON.parse(event as string)).toThrow(/not valid JSON/);
  });

  it("applies the delivered object without throwing", () => {
    const event = deliver(JSON.stringify({ type: "progress", ...counters })) as ScanEvent;
    expect(() => applyScanEvent(event)).not.toThrow();
    expect(applyScanEvent(event).patch.progress).toEqual(counters);
  });
});

describe("applyScanEvent", () => {
  it("progress keeps the scan running and updates the counters", () => {
    const { patch, openRoot } = applyScanEvent({ type: "progress", ...counters });
    expect(patch).toEqual({ phase: "scanning", progress: counters });
    expect(openRoot).toBeNull();
  });

  it("complete stops scanning, clears progress and opens the root", () => {
    const { patch, openRoot } = applyScanEvent({
      type: "complete",
      rootId: 7,
      tier: "walker",
      ...counters,
    });
    expect(patch).toEqual({ phase: "done", progress: null, rootId: 7, tailName: "root" });
    expect(openRoot).toBe(7);
  });

  it("complete without a root opens nothing", () => {
    const { patch, openRoot } = applyScanEvent({ type: "complete", rootId: null, ...counters });
    expect(patch.phase).toBe("done");
    expect(patch.progress).toBeNull();
    expect(openRoot).toBeNull();
  });

  it("cancelled returns to idle", () => {
    expect(applyScanEvent({ type: "cancelled" })).toEqual({
      patch: { phase: "idle", progress: null },
      openRoot: null,
    });
  });

  it("error surfaces the message", () => {
    const { patch } = applyScanEvent({ type: "error", message: "denied: C:\\" });
    expect(patch).toEqual({ phase: "error", error: "denied: C:\\", progress: null });
  });

  it("ignores an event type this build does not know", () => {
    const { patch, openRoot } = applyScanEvent({ type: "future" } as unknown as ScanEvent);
    expect(patch).toEqual({});
    expect(openRoot).toBeNull();
  });
});

describe("store wiring", () => {
  const store = readFileSync(new URL("./store.ts", import.meta.url), "utf8");

  it("does not parse the channel payload again", () => {
    const handler = /channel\.onmessage\s*=[\s\S]{0,400}?\n {4}\};/.exec(store)?.[0] ?? "";
    expect(handler).toContain("applyScanEvent");
    expect(handler).not.toContain("JSON.parse");
  });

  it("types the channel as the event union", () => {
    expect(store).toContain("new Channel<ScanEvent>()");
  });
});
