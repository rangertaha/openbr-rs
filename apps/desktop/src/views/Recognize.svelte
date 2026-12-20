<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { open } from "@tauri-apps/plugin-dialog";
  import { api, sourceUrl } from "../lib/api";
  import {
    IMAGE_EXTENSIONS,
    VIDEO_EXTENSIONS,
    baseName,
    clock,
    decisionLabel,
    errorMessage,
    mediaKind,
    percent,
    pose,
    poseHint,
    score,
  } from "../lib/format";
  import { isTyping, keyName } from "../lib/keys";
  import { move } from "../lib/queue";
  import { app, notify, notifyError } from "../lib/stores.svelte";
  import type { Job, JobEvent, RecognizedImage } from "../lib/types";
  import { applyEvent, emptyVideo, tally, type VideoState } from "../lib/video";
  import CandidateList from "../components/CandidateList.svelte";
  import FaceOverlay from "../components/FaceOverlay.svelte";
  import Thumb from "../components/Thumb.svelte";
  import Timeline from "../components/Timeline.svelte";

  let gallery = $state(app.settings?.gallery ?? "");
  let k = $state(app.settings?.k ?? 5);
  let fps = $state(app.settings?.fps ?? 2);
  let maxFrames = $state<number | null>(null);
  let store = $state(true);
  let url = $state("");
  let urlInput: HTMLInputElement;

  let mode = $state<"idle" | "image" | "video">("idle");
  let busy = $state(false);
  let error = $state("");
  let dragging = $state(false);

  let image = $state<RecognizedImage | null>(null);
  let selFace = $state(0);
  let showLandmarks = $state(true);
  let showPose = $state(true);

  let job = $state<Job | null>(null);
  let source = $state("");
  let video = $state<VideoState>(emptyVideo());
  let selTrack = $state(-1);
  let cancelling = $state(false);

  const running = $derived(mode === "video" && job !== null && !video.done);
  const track = $derived(video.tracks.find((t) => t.track === selTrack) ?? null);
  const counts = $derived(tally(video.tracks));

  function reset() {
    error = "";
    image = null;
    job = null;
    video = emptyVideo();
    selTrack = -1;
    selFace = 0;
    cancelling = false;
  }

  function onEvent(e: JobEvent) {
    const before = video.tracks.length;
    video = applyEvent(video, e.seq, e.event);
    if (selTrack < 0 && video.tracks.length > before) selTrack = video.tracks[0].track;
    if (video.done && e.event.type === "done") {
      notify(`${source}: ${e.event.tracks} tracks in ${e.event.frames} frames${e.event.cancelled ? " (cancelled)" : ""}`);
    }
  }

  async function run(path: string) {
    const kind = mediaKind(path);
    if (!kind) {
      error = `${baseName(path)}: not a photo or video this app knows`;
      return;
    }
    if (running) {
      notify("A job is running: cancel it first (Esc)", "error");
      return;
    }
    reset();
    busy = true;
    source = baseName(path);
    try {
      if (kind === "image") {
        mode = "image";
        image = await api.recognizeImage(path, { gallery, k, store });
      } else {
        mode = "video";
        job = await api.videoStart({ kind: "file", value: path }, { gallery, k, fps, max_frames: maxFrames, store }, onEvent);
      }
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  async function runUrl() {
    if (!url.trim()) return;
    if (running) {
      notify("A job is running: cancel it first (Esc)", "error");
      return;
    }
    reset();
    busy = true;
    mode = "video";
    source = url.trim();
    try {
      job = await api.videoStart({ kind: "url", value: url.trim() }, { gallery, k, fps, max_frames: maxFrames, store }, onEvent);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  async function follow(id: string) {
    reset();
    mode = "video";
    try {
      job = await api.jobFollow(id, 0, onEvent);
      source = typeof job.params.source === "string" ? job.params.source : id;
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function cancel() {
    if (!job || !running) return;
    cancelling = true;
    try {
      job = await api.jobCancel(job.id);
    } catch (e) {
      notifyError(e);
      cancelling = false;
    }
  }

  async function pick() {
    const path = await open({
      multiple: false,
      directory: false,
      filters: [
        { name: "Photos and videos", extensions: [...IMAGE_EXTENSIONS, ...VIDEO_EXTENSIONS] },
        { name: "Photos", extensions: IMAGE_EXTENSIONS },
        { name: "Videos", extensions: VIDEO_EXTENSIONS },
      ],
    });
    if (typeof path === "string") run(path);
  }

  function onkeydown(e: KeyboardEvent) {
    const key = keyName(e);
    if (key === "ctrl+o") {
      pick();
      e.preventDefault();
    } else if (key === "ctrl+l") {
      urlInput?.focus();
      e.preventDefault();
    } else if (key === "escape" && running && !app.help && !app.about) {
      cancel();
      e.preventDefault();
    } else if (!isTyping(e.target) && (key === "j" || key === "k")) {
      const d = key === "j" ? 1 : -1;
      if (mode === "image" && image) selFace = Math.max(0, move(selFace, d, image.result.faces.length));
      if (mode === "video" && video.tracks.length) {
        const i = video.tracks.findIndex((t) => t.track === selTrack);
        selTrack = video.tracks[move(i, d, video.tracks.length)].track;
      }
    }
  }

  function openIdentity(id: string) {
    app.openIdentity = id;
    app.view = "identities";
  }

  onMount(() => {
    if (app.openJob) {
      const id = app.openJob;
      app.openJob = null;
      follow(id);
    }
    const un = getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "enter" || e.payload.type === "over") dragging = true;
      else if (e.payload.type === "leave") dragging = false;
      else if (e.payload.type === "drop") {
        dragging = false;
        if (e.payload.paths.length) run(e.payload.paths[0]);
      }
    });
    return () => {
      un.then((f) => f());
    };
  });
</script>

<svelte:window {onkeydown} />

<div class="view">
  <div class="toolbar">
    <button class="primary" onclick={pick} disabled={busy} title="Ctrl+O">Open photo or video</button>
    <form class="row" onsubmit={(e) => { e.preventDefault(); runUrl(); }}>
      <input bind:this={urlInput} bind:value={url} placeholder="rtsp://camera/stream or https://..." size="34" aria-label="Stream URL" title="Ctrl+L" />
      <button type="submit" disabled={busy || !url.trim()}>Watch stream</button>
    </form>
    <span class="spacer"></span>
    <label class="field">Gallery
      <select bind:value={gallery}>
        <option value="">Everyone</option>
        {#each app.galleries as g (g.id)}<option value={g.name}>{g.name}</option>{/each}
      </select>
    </label>
    <label class="field">Top k<input type="number" min="1" max="100" bind:value={k} style="width: 60px" /></label>
    <label class="field">FPS<input type="number" min="0.1" max="30" step="0.5" bind:value={fps} style="width: 64px" /></label>
    <label class="field">Max frames<input type="number" min="1" placeholder="all" bind:value={maxFrames} style="width: 76px" /></label>
    <label class="check small" title="Keep the faces for the review queue"><input type="checkbox" bind:checked={store} /> Keep faces</label>
  </div>

  {#if error}<div class="error-box banner">{error}</div>{/if}

  {#if mode === "idle"}
    <div class={["drop", { dragging }]}>
      <div>
        <h1>Drop a photo or video here</h1>
        <p class="muted">or press <kbd>Ctrl+O</kbd> to open one, or enter a stream URL above.</p>
        <p class="muted small">Faces found are kept for the review queue unless you untick "Keep faces". Every query goes into the audit log.</p>
      </div>
    </div>
  {:else if mode === "image"}
    <div class="split">
      <div class={["stage", { dragging }]}>
        {#if busy}
          <div class="empty">Recognizing {source}...</div>
        {:else if image}
          <FaceOverlay
            src={image.image}
            width={image.result.width}
            height={image.result.height}
            faces={image.result.faces.map((f, i) => ({
              face: f.face,
              decision: f.decision,
              label: `${i + 1} ${f.decision !== "no_match" && f.candidates[0] ? f.candidates[0].name : ""}`,
            }))}
            selected={selFace}
            onselect={(i) => (selFace = i)}
            landmarks={showLandmarks}
            pose={showPose}
          />
        {/if}
      </div>
      <aside class="side stack">
        {#if image}
          <div>
            <h2>{image.name}</h2>
            <p class="muted small">
              {image.result.width}x{image.result.height}, {image.result.faces.length} faces, model {image.result.model},
              threshold {score(image.result.thresholds.threshold)}{image.result.thresholds.calibrated ? " (calibrated)" : ""}
              {image.result.gallery ? `, gallery ${image.result.gallery}` : ""}
            </p>
            <div class="row small">
              <label class="check"><input type="checkbox" bind:checked={showLandmarks} /> Landmarks</label>
              <label class="check"><input type="checkbox" bind:checked={showPose} /> Head pose</label>
            </div>
          </div>
          {#if image.result.faces.length === 0}
            <p class="muted">No faces found.</p>
          {/if}
          {#each image.result.faces as f, i (i)}
            <div class={["card face-card", { sel: i === selFace }]} role="button" tabindex="0" onclick={() => (selFace = i)} onkeydown={(e) => e.key === "Enter" && (selFace = i)}>
              <div class="row">
                <strong>Face {i + 1}</strong>
                <span class={`badge ${f.decision}`}>{decisionLabel(f.decision)}</span>
                <span class="spacer"></span>
                {#if f.face_id}<Thumb face={f.face_id} size="small" />{/if}
              </div>
              <p class="small muted">
                box {Math.round(f.face.bbox.x)},{Math.round(f.face.bbox.y)} {Math.round(f.face.bbox.width)}x{Math.round(f.face.bbox.height)},
                detector {percent(f.face.score)}, quality {score(f.quality)}<br />
                pose <span class="mono">{pose(f.face.pose)}</span> ({poseHint(f.face.pose)})
                {#if f.face_id}<br /><span class="mono">{f.face_id}</span>{/if}
              </p>
              {#if i === selFace}
                <CandidateList candidates={f.candidates} onopen={openIdentity} />
              {:else if f.candidates[0]}
                <p class="small">{f.candidates[0].name} <span class="mono">{score(f.candidates[0].score)}</span></p>
              {/if}
            </div>
          {/each}
        {/if}
      </aside>
    </div>
  {:else}
    <div class="split">
      <div class="stage video">
        {#if track?.face_id}
          <FaceOverlay
            src={sourceUrl(track.face_id)}
            faces={[{ face: track.face, decision: track.decision, label: `track ${track.track} ${track.decision !== "no_match" && track.candidates[0] ? track.candidates[0].name : ""}` }]}
            selected={0}
          />
        {:else if track}
          <div class="empty">Track {track.track}: the best frame was not kept ("Keep faces" was off).</div>
        {:else}
          <div class="empty">
            {#if busy}Starting...{:else if running}Watching {source}: tracks show here when they end.{:else}No tracks.{/if}
          </div>
        {/if}
      </div>
      <aside class="side stack">
        <div>
          <h2 class="ellipsis" title={source}>{source}</h2>
          {#if job}<p class="muted small mono">{job.id}</p>{/if}
          <div class="row small">
            {#if running}
              <span class="badge running">{cancelling ? "cancelling" : "running"}</span>
            {:else if video.error}
              <span class="badge failed">failed</span>
            {:else if video.done}
              <span class="badge {video.cancelled ? '' : 'succeeded'}">{video.cancelled ? "cancelled" : "done"}</span>
            {/if}
            <span>{video.frames} frames</span>
            <span>{clock(video.ms)}</span>
            {#if video.width}<span class="muted">{video.width}x{video.height} at {video.fps} fps</span>{/if}
            {#if running}<span>{video.activeTracks} open tracks</span>{/if}
          </div>
          {#if running}
            <div class="row" style="margin-top: 8px">
              <div class="progress indeterminate" style="flex: 1"><div></div></div>
              <button class="danger" onclick={cancel} disabled={cancelling} title="Esc">Cancel</button>
            </div>
          {/if}
          {#if video.error}<p class="error-box small">{video.error}</p>{/if}
          <p class="small">
            <span class="badge match">{counts.match} match</span>
            <span class="badge possible">{counts.possible} possible</span>
            <span class="badge no_match">{counts.no_match} no match</span>
          </p>
        </div>
        {#if track}
          <div class="card">
            <div class="row">
              <strong>Track {track.track}</strong>
              <span class={`badge ${track.decision}`}>{decisionLabel(track.decision)}</span>
            </div>
            <p class="small muted">
              {clock(track.first_ms)}-{clock(track.last_ms)}, {track.detections} detections, best at {clock(track.best_ms)},
              quality {score(track.quality)}, pose <span class="mono">{pose(track.face.pose)}</span>
              {#if track.face_id}<br /><span class="mono">{track.face_id}</span>{/if}
            </p>
            <CandidateList candidates={track.candidates} onopen={openIdentity} />
          </div>
        {/if}
        <div class="tracks">
          {#each video.tracks as t (t.track)}
            <button class={["track", { sel: t.track === selTrack }]} onclick={() => (selTrack = t.track)}>
              {#if t.face_id}<Thumb face={t.face_id} size="small" />{:else}<span class="thumb small"></span>{/if}
              <span class="grow">
                <strong>{t.track}</strong>
                {t.decision !== "no_match" && t.candidates[0] ? t.candidates[0].name : "unknown"}
                <span class="muted small">{clock(t.first_ms)}-{clock(t.last_ms)}</span>
              </span>
              <span class={`badge ${t.decision}`}>{t.candidates[0] ? score(t.candidates[0].score) : "-"}</span>
            </button>
          {/each}
          {#each video.live as t (t.track)}
            <div class="track live">
              <span class="thumb small"></span>
              <span class="grow"><strong>{t.track}</strong> in view since {clock(t.ms)}
                <span class="muted small">first guess {t.candidates[0]?.name ?? "none"}</span></span>
              <span class={`badge ${t.decision}`}>{decisionLabel(t.decision)}</span>
            </div>
          {/each}
        </div>
      </aside>
    </div>
    <div class="timeline-wrap">
      <Timeline tracks={video.tracks} live={video.live} duration={video.ms} selected={selTrack} onselect={(t) => (selTrack = t)} />
    </div>
  {/if}
</div>

<style>
  .banner {
    margin: 10px 14px 0;
  }
  .drop {
    flex: 1;
    margin: 14px;
    border: 2px dashed var(--border);
    border-radius: 10px;
    display: flex;
    align-items: center;
    justify-content: center;
    text-align: center;
  }
  .drop.dragging,
  .stage.dragging {
    border-color: var(--accent);
    background: color-mix(in srgb, var(--accent) 8%, transparent);
  }
  .stage {
    padding: 14px;
    background: var(--bg);
    border: 2px solid transparent;
  }
  .face-card {
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .face-card p {
    margin: 0;
  }
  .face-card.sel {
    border-color: var(--focus);
  }
  .tracks {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .track {
    display: flex;
    align-items: center;
    gap: 8px;
    text-align: left;
    padding: 4px 6px;
  }
  .track.sel {
    border-color: var(--focus);
  }
  .track.live {
    border: 1px dashed var(--border);
    border-radius: var(--radius);
  }
  .grow {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .ellipsis {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .timeline-wrap {
    padding: 8px 14px 10px;
    border-top: 1px solid var(--border);
  }
  p {
    margin: 0;
  }
</style>
