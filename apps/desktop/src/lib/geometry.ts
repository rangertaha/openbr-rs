// Drawing helpers for face boxes, pose axes and the track timeline.

import type { DetectedFace } from "./types";

/// The end of a short line from the nose tip that shows where the head
/// points: right for positive yaw, up for positive pitch.
export function poseAxis(face: DetectedFace): { x1: number; y1: number; x2: number; y2: number } | null {
  if (!face.pose || face.landmarks.length < 3) return null;
  const nose = face.landmarks[2];
  const len = face.bbox.width * 0.6;
  const rad = Math.PI / 180;
  return {
    x1: nose.x,
    y1: nose.y,
    x2: nose.x + Math.sin(face.pose.yaw * rad) * len,
    y2: nose.y - Math.sin(face.pose.pitch * rad) * len,
  };
}

/// Stroke width in image pixels that comes out about 2 screen pixels when
/// the image is fitted to the stage, whatever its size.
export function strokeFor(width: number, height: number): number {
  return Math.max(width, height) / 300;
}

export interface Span { first_ms: number; last_ms: number }
export interface Placed<T> { item: T; lane: number; left: number; width: number }

/// Places spans on as few lanes as possible without overlap, with left and
/// width as percentages of `duration`.
export function layoutTimeline<T extends Span>(items: T[], duration: number, minWidth = 0.8): { placed: Placed<T>[]; lanes: number } {
  const total = Math.max(duration, ...items.map((t) => t.last_ms), 1);
  const sorted = [...items].sort((a, b) => a.first_ms - b.first_ms || a.last_ms - b.last_ms);
  const laneEnds: number[] = [];
  const placed: Placed<T>[] = [];
  for (const item of sorted) {
    const left = (item.first_ms / total) * 100;
    const width = Math.max(minWidth, ((item.last_ms - item.first_ms) / total) * 100);
    let lane = laneEnds.findIndex((end) => end <= left);
    if (lane < 0) {
      lane = laneEnds.length;
      laneEnds.push(0);
    }
    laneEnds[lane] = left + width + 0.2;
    placed.push({ item, lane, left, width });
  }
  return { placed, lanes: laneEnds.length };
}
