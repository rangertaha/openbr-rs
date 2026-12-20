// Mirrors of the openbr-api types the app uses (crates/openbr-api/src/types.rs).

export interface Point { x: number; y: number }
export interface BBox { x: number; y: number; width: number; height: number }
export interface HeadPose { yaw: number; pitch: number; roll: number }
export type Decision = "match" | "possible" | "no_match";

export interface DetectedFace {
  bbox: BBox;
  score: number;
  landmarks: Point[];
  pose: HeadPose | null;
}

export interface Thresholds { threshold: number; possible: number; calibrated: boolean }

export interface EngineInfo {
  detector: string;
  recognizer: string;
  dim: number;
  match_threshold: number;
}

export interface Counts {
  identities: number;
  faces: number;
  unassigned_faces: number;
  galleries: number;
  active_jobs: number;
}

export interface Health {
  status: string;
  version: string;
  engine: EngineInfo | null;
  engine_error: string | null;
  counts: Counts;
  uptime_secs: number;
}

export type ErrorKind = "unreachable" | "permission" | "api" | "io" | "other";

export interface CmdError {
  kind: ErrorKind;
  status: number | null;
  code: string | null;
  message: string;
}

export type SocketSource = "settings" | "environment" | "default";

export interface Status {
  socket: string;
  socket_source: SocketSource;
  reachable: boolean;
  health: Health | null;
  error: CmdError | null;
  app_version: string;
}

export interface Settings {
  socket: string;
  operator: string;
  theme: "system" | "light" | "dark";
  gallery: string;
  k: number;
  fps: number;
}

export interface Identity {
  id: string;
  name: string;
  external_id: string | null;
  metadata: Record<string, unknown>;
  tags: string[];
  galleries: string[];
  faces: number;
  created: string;
  updated: string;
}

export interface NewIdentity {
  name: string;
  external_id: string | null;
  metadata: Record<string, unknown>;
  tags: string[];
  galleries: string[];
}

export interface IdentityPatch {
  name?: string;
  external_id?: string;
  metadata?: Record<string, unknown>;
  tags?: string[];
}

export interface FaceSource {
  kind: string;
  name: string;
  frame: number | null;
  timestamp_ms: number | null;
  stored: boolean;
}

export interface Face {
  id: string;
  identity_id: string | null;
  identity_name: string | null;
  source: FaceSource;
  bbox: BBox;
  landmarks: Point[];
  det_score: number;
  pose: HeadPose | null;
  quality: number;
  models: string[];
  outlier: boolean;
  track: string | null;
  created: string;
  updated: string;
}

export interface Page<T> { items: T[]; total: number; offset: number }

export interface IdentityDetail { identity: Identity; faces: Face[]; total_faces: number }

export interface EnrollResponse { identity: Identity; face: Face; warnings: string[] }

export interface EnrollOutcome {
  file: string;
  enrolled: EnrollResponse | null;
  error: CmdError | null;
}

export interface Gallery {
  id: string;
  name: string;
  description: string;
  members: number;
  thresholds: Thresholds;
  calibration: Record<string, unknown> | null;
  created: string;
  updated: string;
}

export interface Model {
  id: string;
  role: string;
  name: string;
  version: string;
  license: string;
  source: string;
  url: string;
  sha256: string;
  file: string;
  present: boolean;
  active: boolean;
}

export interface Models {
  dir: string;
  engine: EngineInfo | null;
  engine_error: string | null;
  models: Model[];
}

export interface Candidate {
  identity_id: string;
  name: string;
  external_id: string | null;
  score: number;
  confidence: number;
  decision: Decision;
}

export interface FaceResult {
  face_id: string | null;
  face: DetectedFace;
  quality: number;
  decision: Decision;
  candidates: Candidate[];
}

export interface RecognizeResponse {
  width: number;
  height: number;
  gallery: string | null;
  model: string;
  thresholds: Thresholds;
  faces: FaceResult[];
}

export interface RecognizedImage { name: string; image: string; result: RecognizeResponse }

export interface FaceCandidates {
  face_id: string;
  gallery: string | null;
  model: string;
  thresholds: Thresholds;
  decision: Decision;
  candidates: Candidate[];
}

export interface QueueItem { face: Face; candidates: FaceCandidates }
export interface ReviewQueue { total: number; offset: number; items: QueueItem[] }

export type JobState = "queued" | "running" | "succeeded" | "failed" | "cancelled";

export interface Job {
  id: string;
  kind: string;
  state: JobState;
  progress: number | null;
  message: string;
  params: Record<string, unknown>;
  result: Record<string, unknown> | null;
  error: string | null;
  events: number;
  created: string;
  updated: string;
}

export interface JobEvent { seq: number; event: VideoEvent }

export interface TrackResult {
  track: number;
  face_id: string | null;
  first_ms: number;
  last_ms: number;
  detections: number;
  face: DetectedFace;
  quality: number;
  best_ms: number;
  decision: Decision;
  candidates: Candidate[];
}

export type VideoEvent =
  | { type: "started"; width: number; height: number; fps: number }
  | { type: "track_started"; track: number; ms: number; face: DetectedFace; candidates: Candidate[]; decision: Decision }
  | ({ type: "track" } & TrackResult)
  | { type: "progress"; frames: number; ms: number; active_tracks: number }
  | { type: "done"; frames: number; tracks: number; cancelled: boolean }
  | { type: "error"; error: string };

export type JobRequest =
  | { kind: "calibrate"; gallery: string; target_fmr: number | null }
  | { kind: "refresh_prototypes"; gallery: string | null }
  | { kind: "reembed" };

export interface ReviewResponse { review: { id: string; decision: string }; face: Face }

export interface AuditEntry {
  seq: number;
  time: string;
  client: string;
  operator: string;
  uid: number | null;
  pid: number | null;
  action: string;
  target: string;
  source: string;
  detail: unknown;
}

export interface FetchOutput { ok: boolean; output: string }

export type VideoSource = { kind: "file"; value: string } | { kind: "url"; value: string };
