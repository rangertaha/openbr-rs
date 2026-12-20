// Audit log helpers: openbrd filters by action prefix and target; the rest
// is filtered here.

import type { AuditEntry } from "./types";

export interface AuditFilter {
  operator: string;
  client: string;
  text: string;
}

export function matches(e: AuditEntry, f: AuditFilter): boolean {
  if (f.operator && !e.operator.toLowerCase().includes(f.operator.toLowerCase())) return false;
  if (f.client && e.client !== f.client) return false;
  if (f.text) {
    const t = f.text.toLowerCase();
    const hay = `${e.action} ${e.target} ${e.source} ${JSON.stringify(e.detail)}`.toLowerCase();
    if (!hay.includes(t)) return false;
  }
  return true;
}

/// Adds newer entries to a newest-first list, skipping ones already there.
export function prepend(list: AuditEntry[], newer: AuditEntry[]): AuditEntry[] {
  const top = list[0]?.seq ?? 0;
  const fresh = newer.filter((e) => e.seq > top).sort((a, b) => b.seq - a.seq);
  return fresh.length ? [...fresh, ...list] : list;
}

/// Distinct values of a field, sorted, for filter menus.
export function distinct(list: AuditEntry[], key: "client" | "action"): string[] {
  return [...new Set(list.map((e) => e[key]))].sort();
}

/// A one-line summary of an entry's detail.
export function summary(detail: unknown): string {
  if (detail == null) return "";
  if (typeof detail !== "object") return String(detail);
  const parts: string[] = [];
  for (const [k, v] of Object.entries(detail as Record<string, unknown>)) {
    if (v == null || v === "") continue;
    const s = typeof v === "object" ? JSON.stringify(v) : String(v);
    parts.push(`${k}=${s.length > 60 ? `${s.slice(0, 57)}...` : s}`);
  }
  return parts.join(" ");
}
