<script lang="ts">
  import { sourceUrl } from "../lib/api";
  import { clock, dateTime, pose, score } from "../lib/format";
  import type { Face } from "../lib/types";
  import FaceOverlay from "./FaceOverlay.svelte";
  import Modal from "./Modal.svelte";

  let { face, onclose }: { face: Face; onclose: () => void } = $props();
</script>

<Modal title={face.source.name} {onclose} wide>
  {#if face.source.stored}
    <div class="frame">
      <FaceOverlay
        src={sourceUrl(face.id)}
        faces={[{ face: { bbox: face.bbox, landmarks: face.landmarks, pose: face.pose, score: face.det_score }, decision: face.identity_id ? "match" : "no_match", label: face.identity_name ?? "" }]}
        selected={0}
      />
    </div>
  {:else}
    <p class="muted">The source image was not kept.</p>
  {/if}
  <p class="small muted">
    <span class="mono">{face.id}</span>, {face.source.kind}
    {#if face.source.timestamp_ms != null}at {clock(face.source.timestamp_ms)}{/if},
    quality {score(face.quality)}, pose <span class="mono">{pose(face.pose)}</span>, added {dateTime(face.created)}
    {#if face.track}, track <span class="mono">{face.track}</span>{/if}
  </p>
</Modal>

<style>
  .frame {
    height: 60vh;
    background: var(--bg);
    border-radius: var(--radius);
  }
  p {
    margin: 0;
  }
</style>
