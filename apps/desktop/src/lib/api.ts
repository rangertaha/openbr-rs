// Thin wrappers over the Tauri commands in src-tauri/src/lib.rs. The web
// view never opens the socket; everything goes through these.

import { Channel, invoke } from "@tauri-apps/api/core";
import type * as T from "./types";

export const api = {
  settingsGet: () => invoke<T.Settings>("settings_get"),
  settingsSet: (settings: T.Settings) => invoke<T.Settings>("settings_set", { settings }),
  status: () => invoke<T.Status>("status"),

  models: () => invoke<T.Models>("models"),
  modelActivate: (id: string) => invoke<T.Job | null>("model_activate", { id }),
  modelsReload: () => invoke<T.Models>("models_reload"),
  modelsFetch: (dir: string) => invoke<T.FetchOutput>("models_fetch", { dir }),

  recognizeImage: (path: string, opts: { gallery: string; k: number; store: boolean }) =>
    invoke<T.RecognizedImage>("recognize_image", { path, opts }),
  videoStart: (
    source: T.VideoSource,
    opts: { gallery: string; k: number; fps: number; max_frames: number | null; store: boolean },
    onEvent: (e: T.JobEvent) => void,
  ) => {
    const ch = new Channel<T.JobEvent>();
    ch.onmessage = onEvent;
    return invoke<T.Job>("video_start", { source, opts, on_event: ch });
  },
  jobFollow: (id: string, after: number, onEvent: (e: T.JobEvent) => void) => {
    const ch = new Channel<T.JobEvent>();
    ch.onmessage = onEvent;
    return invoke<T.Job>("job_follow", { id, after, on_event: ch });
  },

  identities: (q: string, gallery: string, limit: number, offset: number) =>
    invoke<T.Page<T.Identity>>("identities", { q, gallery, limit, offset }),
  identityGet: (id: string) => invoke<T.IdentityDetail>("identity_get", { id }),
  identityCreate: (identity: T.NewIdentity) => invoke<T.Identity>("identity_create", { identity }),
  identityUpdate: (id: string, patch: T.IdentityPatch) =>
    invoke<T.Identity>("identity_update", { id, patch }),
  identityDelete: (id: string) => invoke<T.Identity>("identity_delete", { id }),
  identityMerge: (into: string, from: string[]) => invoke<T.Identity>("identity_merge", { into, from }),
  identityEnroll: (id: string, paths: string[], allowTurned: boolean) =>
    invoke<T.EnrollOutcome[]>("identity_enroll", { id, paths, allow_turned: allowTurned }),
  identityAttach: (id: string, faceIds: string[]) =>
    invoke<T.Identity>("identity_attach", { id, face_ids: faceIds }),
  identityDetach: (id: string, face: string) => invoke<T.Identity>("identity_detach", { id, face }),

  faces: (identity: string | null, unassigned: boolean, limit: number, offset: number) =>
    invoke<T.Page<T.Face>>("faces", { identity, unassigned, limit, offset }),
  faceGet: (id: string) => invoke<T.Face>("face_get", { id }),
  faceDelete: (id: string) => invoke<T.Face>("face_delete", { id }),
  faceCandidates: (id: string, gallery: string, k: number) =>
    invoke<T.FaceCandidates>("face_candidates", { id, gallery, k }),
  faceReview: (face: string, identityId: string, decision: "confirm" | "reject", note = "") =>
    invoke<T.ReviewResponse>("face_review", { face, identity_id: identityId, decision, note }),
  faceAssign: (face: string, identityId: string, note = "") =>
    invoke<T.ReviewResponse>("face_assign", { face, identity_id: identityId, note }),
  reviewQueue: (gallery: string, k: number, limit: number, offset: number) =>
    invoke<T.ReviewQueue>("review_queue", { gallery, k, limit, offset }),

  galleries: () => invoke<T.Gallery[]>("galleries"),
  galleryCreate: (name: string, description: string) =>
    invoke<T.Gallery>("gallery_create", { gallery: { name, description } }),
  galleryUpdate: (id: string, patch: { description?: string; threshold?: number; possible?: number }) =>
    invoke<T.Gallery>("gallery_update", { id, patch }),
  galleryDelete: (id: string) => invoke<T.Gallery>("gallery_delete", { id }),
  galleryAdd: (id: string, identityIds: string[]) =>
    invoke<T.Gallery>("gallery_add", { id, identity_ids: identityIds }),
  galleryRemove: (id: string, identity: string) => invoke<T.Gallery>("gallery_remove", { id, identity }),

  jobs: (limit: number) => invoke<T.Job[]>("jobs", { limit }),
  jobGet: (id: string) => invoke<T.Job>("job_get", { id }),
  jobStart: (request: T.JobRequest) => invoke<T.Job>("job_start", { request }),
  jobCancel: (id: string) => invoke<T.Job>("job_cancel", { id }),

  audit: (filter: { after?: number | null; action: string; target: string; limit: number }) =>
    invoke<T.AuditEntry[]>("audit", { filter }),
};

/// URL of a stored face's aligned crop, served by the app's openbr:// protocol.
export function cropUrl(faceId: string): string {
  return `openbr://localhost/crop/${encodeURIComponent(faceId)}`;
}

/// URL of the image or video frame a face was found in.
export function sourceUrl(faceId: string): string {
  return `openbr://localhost/source/${encodeURIComponent(faceId)}`;
}
