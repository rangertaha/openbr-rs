import { describe, expect, it } from "vitest";
import { layoutTimeline, poseAxis, strokeFor } from "./geometry";
import { keyName, isTyping } from "./keys";
import { move, nextIndex, split } from "./queue";
import type { DetectedFace, QueueItem, TrackResult } from "./types";
import { applyEvent, emptyVideo, tally } from "./video";

const face: DetectedFace = {
  bbox: { x: 10, y: 10, width: 100, height: 120 },
  score: 0.9,
  landmarks: [
    { x: 40, y: 50 },
    { x: 80, y: 50 },
    { x: 60, y: 70 },
    { x: 45, y: 95 },
    { x: 75, y: 95 },
  ],
  pose: { yaw: 30, pitch: 0, roll: 0 },
};

function track(n: number, first: number, last: number, decision: TrackResult["decision"] = "match"): TrackResult {
  return { track: n, face_id: `face_${n}`, first_ms: first, last_ms: last, detections: 3, face, quality: 0.6, best_ms: first, decision, candidates: [] };
}

describe("video state", () => {
  it("builds tracks from events and ignores repeats", () => {
    let s = emptyVideo();
    s = applyEvent(s, 1, { type: "started", width: 640, height: 360, fps: 2 });
    s = applyEvent(s, 2, { type: "track_started", track: 1, ms: 0, face, candidates: [], decision: "possible" });
    expect(s.live).toHaveLength(1);
    s = applyEvent(s, 3, { type: "progress", frames: 4, ms: 1500, active_tracks: 1 });
    s = applyEvent(s, 4, { type: "track", ...track(1, 0, 1500) });
    expect(s.live).toHaveLength(0);
    expect(s.tracks.map((t) => t.track)).toEqual([1]);
    const again = applyEvent(s, 4, { type: "track", ...track(1, 0, 1500) });
    expect(again).toBe(s);
    s = applyEvent(s, 5, { type: "done", frames: 9, tracks: 1, cancelled: true });
    expect(s).toMatchObject({ width: 640, frames: 9, done: true, cancelled: true, ms: 1500 });
    expect((s.tracks[0] as unknown as Record<string, unknown>).type).toBeUndefined();
  });

  it("records errors and counts decisions", () => {
    const s = applyEvent(emptyVideo(), 0, { type: "error", error: "ffmpeg failed" });
    expect(s).toMatchObject({ error: "ffmpeg failed", done: true });
    expect(tally([track(1, 0, 1), track(2, 0, 1, "no_match"), track(3, 0, 1)])).toEqual({ match: 2, possible: 0, no_match: 1 });
  });
});

describe("geometry", () => {
  it("packs overlapping tracks onto lanes", () => {
    const { placed, lanes } = layoutTimeline([track(1, 0, 5000), track(2, 1000, 3000), track(3, 6000, 9000)], 10_000);
    expect(lanes).toBe(2);
    const byTrack = Object.fromEntries(placed.map((p) => [p.item.track, p]));
    expect(byTrack[1].lane).toBe(0);
    expect(byTrack[2].lane).toBe(1);
    expect(byTrack[3].lane).toBe(0);
    expect(byTrack[3].left).toBeCloseTo(60);
    expect(byTrack[1].width).toBeCloseTo(50);
  });

  it("points the pose axis the way the head turns", () => {
    const a = poseAxis(face)!;
    expect(a.x1).toBe(60);
    expect(a.x2).toBeGreaterThan(a.x1);
    expect(a.y2).toBeCloseTo(a.y1);
    expect(poseAxis({ ...face, pose: null })).toBeNull();
    expect(strokeFor(250, 250)).toBeCloseTo(0.833, 3);
    expect(strokeFor(1008, 336)).toBeCloseTo(3.36);
  });
});

describe("review queue", () => {
  const item = (id: string, decision: QueueItem["candidates"]["decision"], top: number): QueueItem => ({
    face: { id } as QueueItem["face"],
    candidates: {
      face_id: id,
      gallery: null,
      model: "sface-2021dec",
      thresholds: { threshold: 0.363, possible: 0.3, calibrated: false },
      decision,
      candidates: [{ identity_id: "idn_1", name: "A", external_id: null, score: top, confidence: 0.5, decision }],
    },
  });

  it("splits pending matches from unlinked faces, best first", () => {
    const s = split([item("a", "possible", 0.33), item("b", "no_match", 0.1), item("c", "match", 0.8)]);
    expect(s.pending.map((i) => i.face.id)).toEqual(["c", "a"]);
    expect(s.unlinked.map((i) => i.face.id)).toEqual(["b"]);
  });

  it("moves the selection", () => {
    expect(nextIndex(2, 3)).toBe(1);
    expect(nextIndex(0, 3)).toBe(0);
    expect(nextIndex(0, 1)).toBe(-1);
    expect(move(-1, 1, 4)).toBe(0);
    expect(move(-1, -1, 4)).toBe(3);
    expect(move(3, 1, 4)).toBe(3);
    expect(move(0, -1, 0)).toBe(-1);
  });
});

describe("keys", () => {
  const ev = (key: string, mods: Partial<KeyboardEvent> = {}) =>
    ({ key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...mods }) as KeyboardEvent;
  it("names keys", () => {
    expect(keyName(ev("O", { ctrlKey: true, shiftKey: true }))).toBe("ctrl+o");
    expect(keyName(ev("?", { shiftKey: true }))).toBe("?");
    expect(keyName(ev("ArrowDown"))).toBe("arrowdown");
    expect(keyName(ev("Tab", { shiftKey: true }))).toBe("shift+tab");
    expect(keyName(ev(" "))).toBe("space");
  });
  it("knows when the operator is typing", () => {
    expect(isTyping({ tagName: "INPUT" } as unknown as EventTarget)).toBe(true);
    expect(isTyping({ tagName: "DIV", isContentEditable: false } as unknown as EventTarget)).toBe(false);
    expect(isTyping(null)).toBe(false);
  });
});
