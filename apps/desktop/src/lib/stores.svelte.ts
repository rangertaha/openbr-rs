// App-wide state: the current view, daemon status, settings, galleries and
// notices.

import { api } from "./api";
import { errorMessage } from "./format";
import type { Gallery, Settings, Status } from "./types";

export type View = "recognize" | "identities" | "review" | "galleries" | "models" | "audit" | "settings";

export const VIEWS: { id: View; label: string; key: string }[] = [
  { id: "recognize", label: "Recognize", key: "1" },
  { id: "identities", label: "Identities", key: "2" },
  { id: "review", label: "Review", key: "3" },
  { id: "galleries", label: "Galleries", key: "4" },
  { id: "models", label: "Models and jobs", key: "5" },
  { id: "audit", label: "Audit log", key: "6" },
  { id: "settings", label: "Settings", key: "7" },
];

export const app = $state({
  view: "recognize" as View,
  status: null as Status | null,
  settings: null as Settings | null,
  galleries: [] as Gallery[],
  about: false,
  help: false,
  /** Identity to open when the Identities view shows. */
  openIdentity: null as string | null,
  /** Video job to show when the Recognize view shows. */
  openJob: null as string | null,
});

export interface Notice { id: number; kind: "info" | "error"; text: string }
export const notices = $state<Notice[]>([]);
let nextNotice = 1;

export function notify(text: string, kind: Notice["kind"] = "info") {
  const id = nextNotice++;
  notices.push({ id, kind, text });
  setTimeout(() => dismiss(id), kind === "error" ? 8000 : 3500);
}

export function notifyError(e: unknown) {
  notify(errorMessage(e), "error");
}

export function dismiss(id: number) {
  const i = notices.findIndex((n) => n.id === id);
  if (i >= 0) notices.splice(i, 1);
}

export async function refreshStatus() {
  try {
    app.status = await api.status();
  } catch (e) {
    app.status = null;
    notifyError(e);
  }
}

export async function refreshGalleries() {
  if (!app.status?.reachable) return;
  try {
    app.galleries = await api.galleries();
  } catch {
    app.galleries = [];
  }
}

export function applyTheme(theme: Settings["theme"]) {
  document.documentElement.dataset.theme = theme;
}

export function go(view: View) {
  app.view = view;
}
