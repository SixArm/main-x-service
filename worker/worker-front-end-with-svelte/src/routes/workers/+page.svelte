<!--
  Workers list (route "/workers") — search box + result grid. Runs a search
  on load and on every submit; selecting a grid row navigates to detail.

  $state:
    - query — bound search text.
    - workers / total — current results and count.
    - loading / error — request status and failure message.
    - fuzzy / phonetic — search-mode toggles passed to the API.
-->
<script lang="ts">
    import { untrack } from "svelte";
    import { page } from "$app/state";
    import { goto } from "$app/navigation";
    import SearchBox from "#lib/components/SearchBox.svelte";
    import WorkerGrid from "#lib/components/WorkerGrid.svelte";
    import { WorkerRepository } from "#lib/api/workers.js";
    import type { Worker } from "#lib/api/types.js";
    import { t, tf } from "#lib/i18n.svelte.js";

    let query = $state("");
    let workers = $state<Worker[]>([]);
    let next = $state<string | null>(null);
    let loading = $state(false);
    let loadingMore = $state(false);
    let error = $state<string | null>(null);
    let fuzzy = $state(true);
    let phonetic = $state(false);

    const repo = WorkerRepository.withFetch();

    // Counts searches, to discard an answer a later one has replaced.
    let latest = 0;

    // Run a search (or list all when empty). Resets results on failure so
    // stale rows aren't shown alongside an error.
    async function runSearch(q: string) {
        const mine = ++latest;
        loading = true;
        error = null;
        next = null;
        loadingMore = false;
        try {
            const trimmed = q.trim();
            const res = trimmed
                ? await repo.search({
                      q: trimmed,
                      limit: 50,
                      fuzzy,
                      phonetic,
                  })
                : await repo.list({ limit: 50 });
            if (mine !== latest) return;
            workers = res.items;
            next = res.next;
        } catch (err) {
            if (mine !== latest) return;
            error = err instanceof Error ? err.message : String(err);
            workers = [];
            next = null;
        } finally {
            if (mine === latest) loading = false;
        }
    }

    async function loadMore() {
        if (!next || loadingMore) return;
        const mine = latest;
        loadingMore = true;
        error = null;
        try {
            const res = await repo.nextPage(next);
            if (mine !== latest) return;
            // One created between the two fetches moves a row we already
            // hold onto this page; the grid needs each id once.
            const held = new Set(workers.map((r) => r.id));
            workers = [...workers, ...res.items.filter((r) => !held.has(r.id))];
            next = res.next;
        } catch (err) {
            if (mine !== latest) return;
            error = err instanceof Error ? err.message : String(err);
        } finally {
            if (mine === latest) loadingMore = false;
        }
    }

    // Grid row selected → navigate to that worker's detail page.
    function openWorker(worker: Worker) {
        if (worker.id) goto(`/workers/${worker.id}`);
    }

    // Initial load: list all workers once the component is set up. Runs again
    // only when the URL's terms change.
    $effect(() => {
        // Site-wide search (PickerBar) navigates here as `?<terms>`.
        const q = decodeURIComponent(page.url.search.slice(1));
        query = q;
        // The toggles are not dependencies: running again for one would put
        // back these terms over a search typed since.
        untrack(() => void runSearch(q));
    });
</script>

<svelte:head><title>{t("workers.titleTab")}</title></svelte:head>

<header class="row" style="justify-content: space-between">
    <h1>{t("workers.heading")}</h1>
    <a href="/workers/new" class="button primary">{t("workers.new")}</a>
</header>

<section class="surface stack">
    <SearchBox
        bind:value={query}
        placeholder={t("workers.searchPlaceholder")}
        onsearch={runSearch}
    />
    <div class="row small">
        <label>
            <input type="checkbox" bind:checked={fuzzy} />
            {t("workers.fuzzy")}
        </label>
        <label>
            <input type="checkbox" bind:checked={phonetic} />
            {t("workers.phonetic")}
        </label>
        <span class="muted" style="margin-left: auto">
            {loading
                ? t("common.loading")
                : workers.length === 1 && !next
                  ? t("workers.recordsOne")
                  : tf("workers.recordsOther", {
                        count: next ? `${workers.length}+` : workers.length,
                    })}
        </span>
    </div>
    {#if error}
        <div class="banner error">{error}</div>
    {/if}
    <WorkerGrid {workers} onselect={openWorker} />
    {#if next}
        <div class="row">
            <button
                type="button"
                onclick={() => void loadMore()}
                disabled={loadingMore}
            >
                {loadingMore ? t("common.loading") : t("list.more")}
            </button>
        </div>
    {/if}
</section>
