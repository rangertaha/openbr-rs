// Review queue helpers.

import type { QueueItem } from "./types";

export type QueueTab = "pending" | "unlinked";

/// Pending matches have a match or possible candidate; the rest are faces
/// nobody recognized yet.
export function tabOf(item: QueueItem): QueueTab {
  return item.candidates.decision === "no_match" ? "unlinked" : "pending";
}

export function split(items: QueueItem[]): Record<QueueTab, QueueItem[]> {
  const out: Record<QueueTab, QueueItem[]> = { pending: [], unlinked: [] };
  for (const it of items) out[tabOf(it)].push(it);
  out.pending.sort((a, b) => (b.candidates.candidates[0]?.score ?? 0) - (a.candidates.candidates[0]?.score ?? 0));
  return out;
}

/// The selection after removing the item at `index` from a list that had
/// `length` items: the next one, or the new last one.
export function nextIndex(index: number, length: number): number {
  const left = length - 1;
  if (left <= 0) return -1;
  return Math.min(index, left - 1);
}

/// Moves a selection by `delta`, kept inside the list.
export function move(index: number, delta: number, length: number): number {
  if (length === 0) return -1;
  if (index < 0) return delta > 0 ? 0 : length - 1;
  return Math.min(length - 1, Math.max(0, index + delta));
}
