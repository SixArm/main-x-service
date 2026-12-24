<!--
  Screening run chart (spec TI-5 / service T-15d): renders chronological
  enrolment periods with pooled p_bar centre line and 3-sigma Shewhart
  control limits (`ucl`/`lcl`), suppressed periods visibly labelled withheld
  (never plotted at 0%), attrition-bias alerts when response rate and
  positive share fall together, and the `uncontrolled_before_after` design
  label always visible.
-->
<script lang="ts">
  import type {
    RunChartData,
    RunChartSplit,
    RunChartSplitSide,
  } from "#lib/api/tba.js";
  import { percent } from "#lib/api/tba.js";
  import { withheldLabel } from "#lib/analytics-transforms.js";
  import { designLabelText, runChartGeometry } from "#lib/screening.js";
  import { t } from "#lib/i18n.svelte.js";

  interface Props {
    design: string;
    chart: RunChartData;
    split: RunChartSplit | null;
    note: string;
    instrumentName: string;
    screenAt: number;
  }

  let { design, chart, split, note, instrumentName, screenAt }: Props = $props();

  const geom = $derived(runChartGeometry(chart));
  const biasAlerts = $derived(
    geom.points.filter((point) => point.attritionBias),
  );
  const Y_TICKS = [0, 0.25, 0.5, 0.75, 1];
</script>

{#snippet splitColumn(label: string, side: RunChartSplitSide, testId: string)}
  <div class="compare-column" data-testid={testId}>
    <h4>{label}</h4>
    {#if side.suppressed}
      <p class="finding">{withheldLabel(side.reason)}</p>
    {:else}
      <p class="muted">
        {side.eligible ?? 0} eligible · {side.measured ?? 0} measured ({side.unmeasured ?? 0} missing)
      </p>
      <div class="tile-row">
        <div>
          <span class="tile-label">Response rate</span>
          <span class="tile-value">{percent(side.response_rate, 1)}</span>
        </div>
        <div>
          <span class="tile-label">Positive share</span>
          <span class="tile-value">{percent(side.positive_share, 1)}</span>
        </div>
      </div>
    {/if}
  </div>
{/snippet}

<div class="design-banner" data-testid="run-chart-design">
  <strong>{t("screening.designHeading")}:</strong>
  <code>{designLabelText(design)}</code>
  <span class="muted">
    — {instrumentName} (threshold ≥ {screenAt}). Descriptive longitudinal monitoring only; no causal attribution.
  </span>
</div>

{#if biasAlerts.length > 0}
  <div class="banner" role="alert" data-testid="attrition-bias-alert">
    <strong>{t("screening.attritionWarning")}:</strong>
    {#each biasAlerts as flagged, idx (flagged.period)}
      {idx > 0 ? "; " : " "}
      <code>{flagged.period}</code>{flagged.attritionNote ? ` (${flagged.attritionNote})` : ""}
    {/each}
  </div>
{/if}

{#if chart.periods.length === 0}
  <p class="muted" data-testid="run-chart-empty">
    No enrolment periods available for this cohort.
  </p>
{:else}
  <div class="chart-wrap">
    <svg
      viewBox={`0 0 ${geom.width} ${geom.height}`}
      role="img"
      aria-label={`Shewhart p-chart screening run chart (${design})`}
      data-testid="run-chart-svg"
    >
      <!-- Horizontal percentage grid lines and Y-axis labels -->
      {#each Y_TICKS as tick (tick)}
        {const ty = $derived(geom.margin.top + (1 - tick) * geom.plotHeight)}
        <line
          x1={geom.margin.left}
          y1={ty}
          x2={geom.margin.left + geom.plotWidth}
          y2={ty}
          stroke="currentColor"
          stroke-opacity="0.14"
        />
        <text
          x={geom.margin.left - 8}
          y={ty + 4}
          text-anchor="end"
          font-size="11"
          fill="currentColor"
          opacity="0.75"
        >
          {(tick * 100).toFixed(0)}%
        </text>
      {/each}

      <!-- Pooled center line (p-bar across unsuppressed periods) -->
      {#if geom.centerLineY !== null && chart.center_line !== null}
        <line
          x1={geom.margin.left}
          y1={geom.centerLineY}
          x2={geom.margin.left + geom.plotWidth}
          y2={geom.centerLineY}
          stroke="#2563eb"
          stroke-width="1.5"
          stroke-dasharray="5 4"
        />
        <text
          x={geom.margin.left + geom.plotWidth - 2}
          y={Math.max(geom.margin.top + 10, geom.centerLineY - 4)}
          text-anchor="end"
          font-size="10"
          fill="#2563eb"
        >
          p̄ {percent(chart.center_line, 1)}
        </text>
      {/if}

      <!-- 3-sigma Shewhart UCL / LCL stepped limits per unsuppressed period -->
      {#each geom.uclSegments as seg (seg.x1 + ":" + seg.y)}
        <line
          x1={seg.x1}
          y1={seg.y}
          x2={seg.x2}
          y2={seg.y}
          stroke="#b91c1c"
          stroke-width="1.25"
          stroke-dasharray="2 2"
        />
      {/each}
      {#each geom.lclSegments as seg (seg.x1 + ":" + seg.y)}
        <line
          x1={seg.x1}
          y1={seg.y}
          x2={seg.x2}
          y2={seg.y}
          stroke="#b91c1c"
          stroke-width="1.25"
          stroke-dasharray="2 2"
        />
      {/each}

      <!-- Trend line connecting unsuppressed periods -->
      {#if geom.sharePath}
        <path
          d={geom.sharePath}
          fill="none"
          stroke="#0f766e"
          stroke-width="2"
        />
      {/if}

      <!-- Period points + X-axis period labels -->
      {#each geom.points as point (point.period)}
        {#if point.suppressed}
          <text
            x={point.x}
            y={geom.margin.top + geom.plotHeight / 2}
            text-anchor="middle"
            font-size="10"
            fill="currentColor"
            opacity="0.7"
          >
            Withheld
          </text>
        {:else if point.y !== null}
          {#if point.specialCause}
            <circle
              cx={point.x}
              cy={point.y}
              r={7}
              fill="none"
              stroke="#b91c1c"
              stroke-width="1.5"
            />
          {/if}
          <circle
            cx={point.x}
            cy={point.y}
            r={4.2}
            fill={point.specialCause ? "#b91c1c" : point.attritionBias ? "#d97706" : "#0f766e"}
          >
            <title>
              {point.period}: {percent(point.positiveShare, 1)} positive ({point.positive ?? 0}/{point.measured ?? 0} measured, {point.unmeasured ?? 0} missing)
            </title>
          </circle>
        {/if}
        <text
          x={point.x}
          y={geom.height - 16}
          text-anchor="middle"
          font-size="10.5"
          fill="currentColor"
          opacity="0.85"
        >
          {point.period}
        </text>
      {/each}
    </svg>
  </div>

  <table data-testid="run-chart-table">
    <thead>
      <tr>
        <th scope="col">Period</th>
        <th scope="col">Eligible</th>
        <th scope="col">Measured</th>
        <th scope="col">Missing</th>
        <th scope="col">Response rate</th>
        <th scope="col">Positive</th>
        <th scope="col">Positive share</th>
        <th scope="col">Limits (LCL–UCL)</th>
        <th scope="col">Flags / status</th>
      </tr>
    </thead>
    <tbody>
      {#each chart.periods as point (point.period)}
        <tr>
          <th scope="row"><code>{point.period}</code></th>
          {#if point.suppressed}
            <td colspan="8" class="muted">{withheldLabel(point.reason)}</td>
          {:else}
            <td>{point.eligible ?? 0}</td>
            <td>{point.measured ?? 0}</td>
            <td>{point.unmeasured ?? 0}</td>
            <td>{percent(point.response_rate, 1)}</td>
            <td>{point.positive ?? 0}</td>
            <td>{percent(point.positive_share, 1)}</td>
            <td>{percent(point.lcl, 1)} – {percent(point.ucl, 1)}</td>
            <td>
              {#if point.special_cause}
                <span>Special cause</span>
              {/if}
              {#if point.attrition_bias_flag}
                <span>{point.special_cause ? " · " : ""}Attrition bias</span>
              {/if}
              {#if !point.special_cause && !point.attrition_bias_flag}
                <span class="muted">In control</span>
              {/if}
            </td>
          {/if}
        </tr>
      {/each}
    </tbody>
  </table>
{/if}

{#if split}
  <h3>Comparison split</h3>
  {#if split.mode === "enrolled_on"}
    <p class="muted">Enrolment cutoff: <code>{split.cutoff}</code></p>
    <div class="columns" data-testid="run-chart-split">
      {@render splitColumn(`Before ${split.cutoff}`, split.before, "split-before")}
      {@render splitColumn(`From ${split.cutoff}`, split.after, "split-after")}
    </div>
  {:else}
    <p class="muted">
      Rule split
      {#if split.contains}<code>contains: {split.contains}</code>{/if}
      {#if split.excludes}<code>excludes: {split.excludes}</code>{/if}
    </p>
    <div class="columns" data-testid="run-chart-split">
      {@render splitColumn("Matched", split.matched, "split-matched")}
      {@render splitColumn("Complement", split.complement, "split-complement")}
    </div>
  {/if}
{/if}

<p class="muted">{note}</p>

<style>
  .design-banner {
    margin: 0.75rem 0;
    padding: 0.65rem 0.9rem;
    border-left: 3px solid #2563eb;
    background: rgb(37 99 235 / 0.06);
    border-radius: 4px;
    font-size: 0.9rem;
  }
  .chart-wrap {
    overflow-x: auto;
    margin: 0.75rem 0;
  }
  svg {
    display: block;
    width: 100%;
    max-width: 680px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.9rem;
    margin-bottom: 1rem;
  }
  th,
  td {
    text-align: left;
    padding: 0.35rem 0.5rem;
    border-bottom: 1px solid rgb(128 128 128 / 0.18);
  }
  td {
    font-variant-numeric: tabular-nums;
  }
  .columns {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(15rem, 1fr));
    gap: 1rem;
    margin: 0.75rem 0 1rem;
  }
  .compare-column {
    border: 1px solid rgb(128 128 128 / 0.25);
    border-radius: 6px;
    padding: 0.75rem 1rem;
  }
  .compare-column h4 {
    margin: 0 0 0.4rem;
  }
  .tile-row {
    display: flex;
    gap: 1.5rem;
    margin-top: 0.5rem;
  }
  .tile-label {
    display: block;
    font-size: 0.75rem;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    opacity: 0.75;
  }
  .tile-value {
    font-size: 1.4rem;
  }
  .finding {
    margin: 0.5rem 0;
    padding: 0.5rem 0.7rem;
    border-left: 3px solid rgb(128 128 128 / 0.4);
    font-size: 0.85rem;
  }
  .muted {
    opacity: 0.78;
    font-size: 0.9rem;
  }
</style>
