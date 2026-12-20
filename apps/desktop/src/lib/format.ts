// Formatting shared by the views. Pure functions, tested in format.test.ts.

import type { CmdError, Decision, HeadPose, Job } from "./types";

export function score(v: number | null | undefined): string {
  return v == null || !Number.isFinite(v) ? "-" : v.toFixed(3);
}

export function percent(v: number | null | undefined): string {
  return v == null || !Number.isFinite(v) ? "-" : `${Math.round(v * 100)}%`;
}

/// Milliseconds as mm:ss.s, or h:mm:ss.s from an hour on (like the CLI).
export function clock(ms: number): string {
  const t = Math.max(0, Math.round(ms / 100)) / 10;
  const h = Math.floor(t / 3600);
  const m = Math.floor((t % 3600) / 60);
  const s = (t % 60).toFixed(1).padStart(4, "0");
  const mm = String(m).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${s}` : `${mm}:${s}`;
}

function signed(v: number): string {
  const r = Math.round(v);
  return r > 0 ? `+${r}` : r === 0 ? "0" : String(r);
}

/// Yaw/pitch/roll in whole degrees with signs, as "+22/-11/-6".
export function pose(p: HeadPose | null | undefined): string {
  return p ? `${signed(p.yaw)}/${signed(p.pitch)}/${signed(p.roll)}` : "-";
}

/// A short reading of the pose for operators.
export function poseHint(p: HeadPose | null | undefined): string {
  if (!p) return "pose unknown";
  const parts: string[] = [];
  if (Math.abs(p.yaw) >= 15) parts.push(`turned ${p.yaw > 0 ? "right" : "left"}`);
  if (Math.abs(p.pitch) >= 15) parts.push(p.pitch > 0 ? "tilted up" : "tilted down");
  if (Math.abs(p.roll) >= 15) parts.push("head tilted");
  return parts.length ? parts.join(", ") : "frontal";
}

export function decisionLabel(d: Decision): string {
  return d === "no_match" ? "no match" : d;
}

export function dateTime(iso: string | null | undefined): string {
  if (!iso) return "-";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

export function ago(iso: string, now: Date = new Date()): string {
  const t = new Date(iso).getTime();
  if (Number.isNaN(t)) return iso;
  const s = Math.round((now.getTime() - t) / 1000);
  if (s < 5) return "just now";
  if (s < 60) return `${s} s ago`;
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  return `${Math.floor(s / 86400)} d ago`;
}

export function uptime(secs: number): string {
  if (secs < 60) return `${secs}s`;
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  return d > 0 ? `${d}d ${h}h` : h > 0 ? `${h}h ${m}m` : `${m}m`;
}

export function isCmdError(e: unknown): e is CmdError {
  return typeof e === "object" && e !== null && "kind" in e && "message" in e;
}

/// The message to show for anything a command threw.
export function errorMessage(e: unknown): string {
  if (isCmdError(e)) return e.message;
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  return "unknown error";
}

export function isUnreachable(e: unknown): boolean {
  return isCmdError(e) && (e.kind === "unreachable" || e.kind === "permission");
}

const JOB_KINDS: Record<string, string> = {
  recognize_video: "Video",
  calibrate: "Calibration",
  refresh_prototypes: "Prototype refresh",
  reembed: "Re-embed",
};

export function jobKind(kind: string): string {
  return JOB_KINDS[kind] ?? kind;
}

/// Progress as a whole percentage, or null when the job does not know.
export function jobProgress(j: Pick<Job, "state" | "progress">): number | null {
  if (j.state === "succeeded") return 100;
  if (j.progress == null) return null;
  return Math.round(Math.min(1, Math.max(0, j.progress)) * 100);
}

/// "a, b ,, c" as ["a", "b", "c"], without duplicates.
export function parseTags(s: string): string[] {
  const out: string[] = [];
  for (const t of s.split(",").map((x) => x.trim())) {
    if (t && !out.includes(t)) out.push(t);
  }
  return out;
}

/// Parses the metadata field: empty is {}, anything else must be a JSON object.
export function parseMetadata(s: string): { ok: true; value: Record<string, unknown> } | { ok: false; error: string } {
  const t = s.trim();
  if (!t) return { ok: true, value: {} };
  try {
    const v = JSON.parse(t);
    if (typeof v !== "object" || v === null || Array.isArray(v)) {
      return { ok: false, error: "metadata must be a JSON object" };
    }
    return { ok: true, value: v };
  } catch (e) {
    return { ok: false, error: `metadata: ${errorMessage(e)}` };
  }
}

export function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

const VIDEO_EXT = ["mp4", "mkv", "avi", "mov", "webm", "m4v", "mpg", "mpeg", "ts", "flv", "wmv", "3gp"];
const IMAGE_EXT = ["jpg", "jpeg", "png", "webp", "bmp", "gif", "tif", "tiff"];

export function mediaKind(path: string): "image" | "video" | null {
  const ext = baseName(path).split(".").pop()?.toLowerCase() ?? "";
  if (IMAGE_EXT.includes(ext)) return "image";
  if (VIDEO_EXT.includes(ext)) return "video";
  return null;
}

export const IMAGE_EXTENSIONS = IMAGE_EXT;
export const VIDEO_EXTENSIONS = VIDEO_EXT;
