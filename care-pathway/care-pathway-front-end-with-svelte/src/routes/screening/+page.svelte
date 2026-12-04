<!--
  Screening reach and T-15d run chart (`/screening`): shows first-screen
  reach, positive share (over catalogued instruments with a threshold),
  CONSORT attrition, and chronological enrolment-period Shewhart p-chart
  limits with the `uncontrolled_before_after` design label always visible.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import AttritionFlowchart from "#lib/components/AttritionFlowchart.svelte";
  import ScreeningRunChart from "#lib/components/ScreeningRunChart.svelte";
  import { CarePathwayRepository } from "#lib/api/care-pathways.js";
  import type { PathwayRef } from "#lib/api/types.js";
  import {
    TbaRepository,
    days,
    percent,
    type Instrument,
    type RunChartPeriodGranularity,
    type ScreeningReachResponse,
    type ScreeningRunChartResponse,
  } from "#lib/api/tba.js";
  import { designLabelText } from "#lib/screening.js";
  import { t } from "#lib/i18n.svelte.js";

  const registry = CarePathwayRepository.withFetch();
  const tba = TbaRepository.withFetch();

  let pathways = $state<PathwayRef[]>([]);
  let instruments = $state<Instrument[]>([]);
  let selectedPathway = $state("");
  let selectedInstrumentId = $state("");
  let statusFilter = $state("all");
  let withinDaysRaw = $state<string | number | null>("");
  let periodGranularity = $state<RunChartPeriodGranularity>("month");
  let timepointFilter = $state("");
  let splitMode = $state<"none" | "enrolled_on" | "rule">("none");
  let splitOnDate = $state("");
  let containsFilter = $state("");
  let excludesFilter = $state("");

  let reach = $state<ScreeningReachResponse | null>(null);
  let runChart = $state<ScreeningRunChartResponse | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);

  const selectedInstrument: Instrument | null = $derived(
    instruments.find((inst) => inst.id === selectedInstrumentId) ?? null,
  );

  onMount(async () => {
    try {
      const [loadedPathways, catalogue] = await Promise.all([
        registry.list(),
        tba.instruments(),
      ]);
      pathways = loadedPathways;
      instruments = catalogue.instruments;
      selectedPathway = loadedPathways[0]?.pid ?? "";
      // Prefer the first instrument that actually has a screening threshold so
      // initial load demonstrates both reach and the run chart immediately.
      selectedInstrumentId =
        catalogue.instruments.find((i) => i.screen_at !== null)?.id ??
        catalogue.instruments[0]?.id ??
        "";
      if (selectedPathway && selectedInstrumentId) {
        await loadScreening();
      }
    } catch (err) {
      error = err instanceof Error ? err.message : "Could not load screening.";
    } finally {
      loading = false;
    }
  });

  async function loadScreening() {
    if (!selectedPathway || !selectedInstrumentId) return;
    error = null;
    reach = null;
    runChart = null;

    const trimmedDays =
      withinDaysRaw === null || withinDaysRaw === undefined
        ? ""
        : String(withinDaysRaw).trim();
    const withinDays = trimmedDays ? Number(trimmedDays) : undefined;
    if (
      withinDays !== undefined &&
      (!Number.isInteger(withinDays) || withinDays < 0)
    ) {
      error = "Within-days window must be a non-negative integer.";
      return;
    }

    if (splitMode === "enrolled_on" && !splitOnDate.trim()) {
      error = "Choose a split cutoff date (YYYY-MM-DD).";
      return;
    }

    try {
      const statusParam = statusFilter === "all" ? undefined : statusFilter;
      const reachPromise = tba.screeningReach(selectedPathway, {
        instrument: selectedInstrumentId,
        withinDays,
        status: statusParam,
      });

      const hasThreshold = selectedInstrument?.screen_at !== null;
      const runChartPromise = hasThreshold
        ? tba.screeningRunChart(selectedPathway, {
            instrument: selectedInstrumentId,
            period: periodGranularity,
            timepoint: timepointFilter.trim() || undefined,
            status: statusParam,
            splitOn:
              splitMode === "enrolled_on"
                ? splitOnDate.trim() || undefined
                : undefined,
            contains:
              splitMode === "rule"
                ? containsFilter.trim() || undefined
                : undefined,
            excludes:
              splitMode === "rule"
                ? excludesFilter.trim() || undefined
                : undefined,
          })
        : Promise.resolve(null);

      [reach, runChart] = await Promise.all([reachPromise, runChartPromise]);
    } catch (err) {
      error = err instanceof Error ? err.message : "Could not load screening.";
    }
  }
</script>

<svelte:head
  ><title>{t("nav.screening")} — {t("brand.name")}</title></svelte:head
>

<h1>{t("screening.title")}</h1>
<p class="muted">
  Screening reach counts an unscreened instance in the denominator; a low
  positive share over a low reach is not a low rate. Read both together, with
  explicit small-cell suppression and descriptive run-chart limits.
</p>

{#if error}
  <p class="banner error" role="alert" data-testid="screening-error">{error}</p>
{/if}

<form
  class="stack surface"
  onsubmit={(event) => {
    event.preventDefault();
    void loadScreening();
  }}
>
  <div class="row">
    <label>
      Pathway
      <select
        bind:value={selectedPathway}
        onchange={() => void loadScreening()}
        data-testid="screening-pathway"
      >
        {#each pathways as pathway (pathway.pid)}
          <option value={pathway.pid}>{pathway.name}</option>
        {/each}
      </select>
    </label>
    <label>
      Instrument
      <select
        bind:value={selectedInstrumentId}
        onchange={() => void loadScreening()}
        data-testid="screening-instrument"
      >
        {#each instruments as inst (inst.id)}
          <option value={inst.id}>
            {inst.name}{inst.screen_at !== null ? ` (≥ ${inst.screen_at})` : " (no threshold)"}
          </option>
        {/each}
      </select>
    </label>
    <label>
      Status
      <select
        bind:value={statusFilter}
        onchange={() => void loadScreening()}
        data-testid="screening-status"
      >
        <option value="all">All</option>
        <option value="open">Open</option>
        <option value="closed">Closed</option>
      </select>
    </label>
    <label>
      Within days
      <input
        type="number"
        min="0"
        step="1"
        placeholder="any"
        bind:value={withinDaysRaw}
        data-testid="screening-within-days"
      />
    </label>
  </div>

  <div class="row">
    <label>
      Period
      <select
        bind:value={periodGranularity}
        onchange={() => void loadScreening()}
        data-testid="run-chart-period"
      >
        <option value="month">Month</option>
        <option value="quarter">Quarter</option>
      </select>
    </label>
    <label>
      Timepoint <small>(optional)</small>
      <input
        type="text"
        placeholder="e.g. Follow-up"
        bind:value={timepointFilter}
        data-testid="run-chart-timepoint"
      />
    </label>
    <label>
      Split
      <select bind:value={splitMode} data-testid="run-chart-split-mode">
        <option value="none">No split</option>
        <option value="enrolled_on">Enrolment date (before / from)</option>
        <option value="rule">Cohort rule (contains / excludes)</option>
      </select>
    </label>

    {#if splitMode === "enrolled_on"}
      <label>
        Cutoff date
        <input
          type="date"
          bind:value={splitOnDate}
          data-testid="run-chart-split-on"
        />
      </label>
    {:else if splitMode === "rule"}
      <label>
        {t("time.contains")}
        <input
          type="text"
          placeholder="urgency:urgent"
          bind:value={containsFilter}
          data-testid="run-chart-contains"
        />
      </label>
      <label>
        {t("time.excludes")}
        <input
          type="text"
          placeholder="outcome:deceased"
          bind:value={excludesFilter}
          data-testid="run-chart-excludes"
        />
      </label>
    {/if}

    <button class="button" type="submit" data-testid="screening-apply">
      Apply
    </button>
  </div>
</form>

{#if loading}
  <p>{t("list.loading")}</p>
{:else if pathways.length === 0}
  <p class="muted">No care pathways stored yet.</p>
{:else}
  <section data-testid="screening-reach">
    <h2>{t("screening.reachHeading")}</h2>
    {#if reach}
      {#if reach.figures.withheld}
        <div class="finding" data-testid="screening-withheld">
          <strong>{t("screening.withheld")}</strong> — {reach.figures.reason}.
          <p class="muted">{reach.figures.note}</p>
        </div>
      {:else}
        <div class="tiles">
          <div class="tile" data-testid="reach-denominator">
            <span class="tile-label">Enrolled</span>
            <span class="tile-value">{reach.figures.denominator.enrolled}</span>
            <span class="tile-note">Cohort denominator ({reach.status})</span>
          </div>
          <div class="tile" data-testid="reach-share">
            <span class="tile-label">Screening reach</span>
            <span class="tile-value"
              >{percent(reach.figures.reach.share, 1)}</span
            >
            <span class="tile-note">
              {reach.figures.reach.screened} screened · {reach.figures.reach.unscreened} unscreened
            </span>
          </div>
          <div class="tile" data-testid="reach-timing">
            <span class="tile-label">Time to first screen</span>
            <span class="tile-value"
              >{days(reach.figures.time_to_first_screen_days.median)}</span
            >
            <span class="tile-note">
              p90 {days(reach.figures.time_to_first_screen_days.p90)} from {reach.anchor}
            </span>
          </div>
          <div class="tile" data-testid="positive-share">
            <span class="tile-label">Screen-positive share</span>
            {#if reach.figures.positive}
              <span class="tile-value"
                >{percent(reach.figures.positive.share, 1)}</span
              >
              <span class="tile-note">
                {reach.figures.positive.count} of {reach.figures.positive.of_screened} screened (≥ {reach.instrument.screen_at})
              </span>
            {:else}
              <span class="tile-value">—</span>
              <span class="tile-note">No endorsed screen threshold</span>
            {/if}
          </div>
        </div>
      {/if}
      <p class="muted">{reach.note}</p>
      <h3>{t("time.attritionHeading")}</h3>
      <AttritionFlowchart steps={reach.attrition} />
    {/if}
  </section>

  <section data-testid="screening-run-chart-section">
    <h2>{t("screening.runChartHeading")}</h2>
    {#if selectedInstrument && selectedInstrument.screen_at === null}
      <div class="finding" data-testid="run-chart-design">
        <strong>{t("screening.designHeading")}:</strong>
        <code>{designLabelText("uncontrolled_before_after")}</code>
      </div>
      <p class="muted" data-testid="run-chart-no-threshold">
        {t("screening.noThreshold")}
      </p>
    {:else if runChart}
      <ScreeningRunChart
        design={runChart.design}
        chart={runChart.run_chart}
        split={runChart.split}
        note={runChart.note}
        instrumentName={runChart.instrument.name}
        screenAt={runChart.instrument.screen_at}
      />
      <h3>{t("time.attritionHeading")}</h3>
      <AttritionFlowchart steps={runChart.attrition} />
    {/if}
  </section>
{/if}

<style>
  .row {
    display: flex;
    gap: 1rem;
    align-items: end;
    flex-wrap: wrap;
  }
  .row label {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(14rem, 1fr));
    gap: 1rem;
    margin: 1rem 0;
  }
  .tile {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    padding: 0.75rem 1rem;
    border-radius: 6px;
    border: 1px solid rgb(128 128 128 / 0.25);
  }
  .tile-label {
    font-size: 0.8rem;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    opacity: 0.75;
  }
  .tile-value {
    font-size: 2rem;
    line-height: 1.1;
  }
  .tile-note {
    font-size: 0.8rem;
    opacity: 0.8;
  }
  .finding {
    margin: 0.75rem 0;
    padding: 0.65rem 0.85rem;
    border-left: 3px solid rgb(128 128 128 / 0.45);
    font-size: 0.9rem;
  }
  .muted {
    opacity: 0.78;
    font-size: 0.9rem;
  }
</style>
