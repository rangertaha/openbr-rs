<script lang="ts" module>
  import type { Decision, DetectedFace } from "../lib/types";
  export interface OverlayFace {
    face: DetectedFace;
    label: string;
    decision: Decision;
  }
</script>

<script lang="ts">
  import { poseAxis, strokeFor } from "../lib/geometry";

  let {
    src,
    width = 0,
    height = 0,
    faces,
    selected = -1,
    onselect,
    landmarks = true,
    pose = true,
  }: {
    src: string;
    width?: number;
    height?: number;
    faces: OverlayFace[];
    selected?: number;
    onselect?: (i: number) => void;
    landmarks?: boolean;
    pose?: boolean;
  } = $props();

  let natural = $state({ w: 0, h: 0 });
  const w = $derived(width || natural.w);
  const h = $derived(height || natural.h);
  const sw = $derived(strokeFor(w, h));
  const font = $derived(Math.max(w, h) / 38);

  function onload(e: Event) {
    const img = e.currentTarget as HTMLImageElement;
    natural = { w: img.naturalWidth, h: img.naturalHeight };
  }
</script>

<div class="overlay">
  <img {src} alt="" {onload} />
  {#if w > 0 && h > 0}
    <svg viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="xMidYMid meet" role="group" aria-label="Detected faces">
      {#each faces as f, i (i)}
        {const b = $derived(f.face.bbox)}
        {const axis = $derived(pose ? poseAxis(f.face) : null)}
        <g
          class={[`face ${f.decision}`, { sel: i === selected }]}
          role="button"
          tabindex="-1"
          aria-label={f.label}
          onclick={() => onselect?.(i)}
          onkeydown={(e) => e.key === "Enter" && onselect?.(i)}
        >
          <rect x={b.x} y={b.y} width={b.width} height={b.height} stroke-width={i === selected ? sw * 2 : sw} rx={sw * 2} />
          {#if landmarks}
            {#each f.face.landmarks as p, j (j)}
              <circle cx={p.x} cy={p.y} r={sw * 1.4} class="lm" />
            {/each}
          {/if}
          {#if axis}
            <line x1={axis.x1} y1={axis.y1} x2={axis.x2} y2={axis.y2} stroke-width={sw * 1.2} class="axis" />
          {/if}
          <text x={b.x} y={Math.max(font, b.y - sw * 2)} font-size={font} stroke-width={sw * 1.5}>{f.label}</text>
        </g>
      {/each}
    </svg>
  {/if}
</div>

<style>
  .overlay {
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 200px;
  }
  img,
  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  .face {
    cursor: pointer;
    outline: none;
  }
  rect {
    fill: transparent;
    stroke: var(--nomatch);
  }
  .match rect {
    stroke: var(--match);
  }
  .possible rect {
    stroke: var(--possible);
  }
  .sel rect {
    stroke: var(--focus);
  }
  .lm {
    fill: #ffd23f;
    stroke: #000;
    stroke-width: 0.5;
  }
  .axis {
    stroke: #ff4fa3;
    stroke-linecap: round;
  }
  text {
    fill: #fff;
    stroke: rgba(0, 0, 0, 0.75);
    paint-order: stroke;
    font-weight: 600;
  }
</style>
