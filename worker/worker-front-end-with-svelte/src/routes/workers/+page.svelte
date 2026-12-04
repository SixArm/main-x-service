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

    // Run a search (or list all when empty). Resets results on failure so
    // stale rows aren't shown alongside an error.
    async function runSearch(q: string) {
        loading = true;
        error = null;
        next = null;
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
            workers = res.items;
            next = res.next;
        } catch (err) {
            error = err instanceof Error ? err.message : String(err);
            workers = [];
            next = null;
        } finally {
            loading = false;
        }
    }

    async function loadMore() {
        if (!next || loadingMore) return;
        loadingMore = true;
        error = null;
        try {
            const res = await repo.nextPage(next);
            workers = [...workers, ...res.items];
            next = res.next;
        } catch (err) {
            error = err instanceof Error ? err.message : String(err);
        } finally {
            loadingMore = false;
        }
    }

    // Grid row selected → navigate to that worker's detail page.
    function openWorker(worker: Worker) {
        if (worker.id) goto(`/workers/${worker.id}`);
    }

    // Initial load: list all workers once the component is set up. (Uses a
    // bare query so it doesn't re-run when fuzzy/phonetic toggles change.)
    $effect(() => {
        // Site-wide search (PickerBar) navigates here as `?<terms>`.
        const q = decodeURIComponent(page.url.search.slice(1));
        query = q;
        void runSearch(q);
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
        <label
            ><input type="checkbox" bind:checked={fuzzy} />
            {t("workers.fuzzy")}</label
        >
        <label
            ><input type="checkbox" bind:checked={phonetic} />
            {t("workers.phonetic")}</label
        >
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
