<!--
  MatchResultsList — renders a list of scored match/dedup candidates.

  Read-only presentation: shows each candidate's name, quality badge,
  percentage score, demographics, a deep link to the record, and an
  expandable per-component score breakdown. Shows an empty-state line when
  there are no results.

  Props:
    - results: MatchResult[] — the candidates to display (already scored).
    - title?: string — section heading; count is appended automatically.
-->
<script lang="ts">
    import type { MatchResult } from "#lib/api/types.js";
    import { t } from "#lib/i18n.svelte.js";

    let props: {
        results: MatchResult[];
        title?: string;
    } = $props();
    const results = $derived(props.results);
    // Default the section heading to the translated "Match results" when the
    // caller doesn't supply one (callers pass their own translated title).
    const title = $derived(props.title ?? t("matchResults.title"));
</script>

<section class="surface stack">
    <h2>{title} <span class="muted small">({results.length})</span></h2>
    {#if results.length === 0}
        <p class="muted">{t("matchResults.noCandidates")}</p>
    {:else}
        <ul class="results">
            {#each results as r}
                <li class="result">
                    <header>
                        <strong>
                            {r.person.name.given.join(" ")}
                            {r.person.name.family}
                        </strong>
                        <!-- data-quality drives the badge colour via CSS. -->
                        <span class="quality" data-quality={r.quality}>
                            {r.quality}
                        </span>
                        <!-- Score is 0..1; render as a whole-number percent. -->
                        <span class="score">{(r.score * 100).toFixed(0)}%</span>
                    </header>
                    <div class="meta small muted">
                        {#if r.person.birth_date}{t("matchResults.dob")}
                            {r.person.birth_date}{/if}
                        {#if r.person.gender}
                            · {r.person.gender}{/if}
                        {#if r.person.id}
                            · <a href={`/persons/${r.person.id}`}>
                                {r.person.id.slice(0, 8)}…
                            </a>{/if}
                    </div>
                    {#if r.score_breakdown}
                        <details>
                            <summary class="small">
                                {t("matchResults.breakdown")}
                            </summary>
                            <ul class="breakdown small">
                                {#each Object.entries(r.score_breakdown) as [field, score]}
                                    <!-- Skip components the matcher didn't score (null). -->
                                    {#if score != null}
                                        <li>
                                            {field}: {(score * 100).toFixed(0)}%
                                        </li>
                                    {/if}
                                {/each}
                            </ul>
                        </details>
                    {/if}
                </li>
            {/each}
        </ul>
    {/if}
</section>

<style>
    .results {
        list-style: none;
        padding: 0;
        margin: 0;
        display: flex;
        flex-direction: column;
        gap: 0.5rem;
    }
    .result {
        padding: 0.625rem 0.75rem;
        border: 1px solid var(--mxi-color-border);
        border-radius: var(--mxi-radius);
    }
    .result header {
        display: flex;
        gap: 0.5rem;
        align-items: baseline;
    }
    .score {
        margin-left: auto;
        font-variant-numeric: tabular-nums;
        font-weight: 600;
    }
    .quality {
        padding: 0.125rem 0.5rem;
        border-radius: 999px;
        font-size: 0.75rem;
        background: #f3f4f6;
    }
    .quality[data-quality="certain"],
    .quality[data-quality="definite"] {
        background: #dcfce7;
        color: var(--mxi-color-success);
    }
    .quality[data-quality="probable"] {
        background: #dbeafe;
        color: var(--mxi-color-primary);
    }
    .quality[data-quality="possible"] {
        background: #fef3c7;
        color: #92400e;
    }
    .quality[data-quality="unlikely"] {
        background: #fee2e2;
        color: var(--mxi-color-danger);
    }
    .meta {
        margin-top: 0.25rem;
    }
    .breakdown {
        margin: 0.25rem 0 0;
        padding-left: 1rem;
    }
</style>
