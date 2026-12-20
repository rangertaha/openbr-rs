<script lang="ts">
  import { clock, decisionLabel } from "../lib/format";
  import { layoutTimeline } from "../lib/geometry";
  import type { TrackResult } from "../lib/types";
  import type { LiveTrack } from "../lib/video";

  let { tracks, live = [], duration, selected = -1, onselect }: {
    tracks: TrackResult[];
    live?: LiveTrack[];
    duration: number;
    selected?: number;
    onselect: (track: number) => void;
  } = $props();

  const spans = $derived([
    ...tracks.map((t) => ({ ...t, live: false })),
    ...live.map((t) => ({ track: t.track, first_ms: t.ms, last_ms: Math.max(t.ms, duration), decision: t.decision, live: true, candidates: t.candidates })),
  ]);
  const layout = $derived(layoutTimeline(spans, duration));
  const total = $derived(Math.max(duration, ...spans.map((s) => s.last_ms), 1));
  const ticks = $derived(Array.from({ length: 6 }, (_, i) => (total * i) / 5));
</script>

<div class="timeline">
  <div class="lanes" style:height={`${Math.max(1, layout.lanes) * 26 + 6}px`}>
    {#each layout.placed as p (p.item.track)}
      <button
        class={[`bar ${p.item.decision}`, { live: p.item.live, sel: p.item.track === selected }]}
        style:left={`${p.left}%`}
        style:width={`${p.width}%`}
        style:top={`${p.lane * 26 + 3}px`}
        title={`track ${p.item.track}: ${clock(p.item.first_ms)}-${clock(p.item.last_ms)} ${decisionLabel(p.item.decision)} ${p.item.candidates[0]?.name ?? ""}`}
        onclick={() => onselect(p.item.track)}
      >
        {p.item.track} {p.item.candidates[0] && p.item.decision !== "no_match" ? p.item.candidates[0].name : ""}
      </button>
    {/each}
  </div>
  <div class="ticks">
    {#each ticks as t, i (i)}
      <span style:left={`${(t / total) * 100}%`}>{clock(t)}</span>
    {/each}
  </div>
</div>

<style>
  .timeline {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--panel);
    padding: 4px 8px 2px;
  }
  .lanes {
    position: relative;
  }
  .bar {
    position: absolute;
    height: 22px;
    padding: 0 5px;
    font-size: 11px;
    overflow: hidden;
    text-overflow: ellipsis;
    border-radius: 4px;
    background: var(--nomatch-bg);
    color: var(--nomatch);
    border: 1px solid var(--nomatch);
    min-width: 18px;
  }
  .bar.match {
    background: var(--match-bg);
    color: var(--match);
    border-color: var(--match);
  }
  .bar.possible {
    background: var(--possible-bg);
    color: var(--possible);
    border-color: var(--possible);
  }
  .bar.live {
    border-style: dashed;
  }
  .bar.sel {
    outline: 2px solid var(--focus);
  }
  .ticks {
    position: relative;
    height: 16px;
    font-size: 10px;
    color: var(--muted);
  }
  .ticks span {
    position: absolute;
    transform: translateX(-50%);
  }
  .ticks span:first-child {
    transform: none;
  }
  .ticks span:last-child {
    transform: translateX(-100%);
  }
</style>
