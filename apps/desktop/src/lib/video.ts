// State of a running video or stream job, built from its events.

import type { Candidate, Decision, DetectedFace, TrackResult, VideoEvent } from "./types";

export interface LiveTrack {
  track: number;
  ms: number;
  face: DetectedFace;
  candidates: Candidate[];
  decision: Decision;
}

export interface VideoState {
  width: number;
  height: number;
  fps: number;
  frames: number;
  ms: number;
  activeTracks: number;
  live: LiveTrack[];
  tracks: TrackResult[];
  done: boolean;
  cancelled: boolean;
  error: string | null;
  lastSeq: number;
}

export function emptyVideo(): VideoState {
  return {
    width: 0,
    height: 0,
    fps: 0,
    frames: 0,
    ms: 0,
    activeTracks: 0,
    live: [],
    tracks: [],
    done: false,
    cancelled: false,
    error: null,
    lastSeq: 0,
  };
}

/// Applies one event and returns the new state; repeated sequence numbers
/// are ignored, so following again after a reconnect is harmless.
export function applyEvent(s: VideoState, seq: number, ev: VideoEvent): VideoState {
  if (seq > 0 && seq <= s.lastSeq) return s;
  const n: VideoState = { ...s, lastSeq: seq > 0 ? seq : s.lastSeq };
  switch (ev.type) {
    case "started":
      return { ...n, width: ev.width, height: ev.height, fps: ev.fps };
    case "track_started":
      return {
        ...n,
        ms: Math.max(n.ms, ev.ms),
        live: [...n.live.filter((t) => t.track !== ev.track), {
          track: ev.track,
          ms: ev.ms,
          face: ev.face,
          candidates: ev.candidates,
          decision: ev.decision,
        }],
      };
    case "progress":
      return { ...n, frames: ev.frames, ms: Math.max(n.ms, ev.ms), activeTracks: ev.active_tracks };
    case "track": {
      const { type: _type, ...t } = ev;
      const tracks = [...n.tracks.filter((x) => x.track !== t.track), t].sort((a, b) => a.first_ms - b.first_ms || a.track - b.track);
      return { ...n, tracks, live: n.live.filter((x) => x.track !== t.track), ms: Math.max(n.ms, t.last_ms) };
    }
    case "done":
      return { ...n, frames: ev.frames, done: true, cancelled: ev.cancelled, live: [], activeTracks: 0 };
    case "error":
      return { ...n, error: ev.error, done: true, live: [] };
    default:
      return n;
  }
}

/// Counts of final track decisions.
export function tally(tracks: TrackResult[]): Record<Decision, number> {
  const out: Record<Decision, number> = { match: 0, possible: 0, no_match: 0 };
  for (const t of tracks) out[t.decision]++;
  return out;
}
