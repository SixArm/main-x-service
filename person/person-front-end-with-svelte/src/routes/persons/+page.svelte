<!--
  Persons list (/persons) — searchable, paginated grid of persons.

  Wraps SearchBox (query + fuzzy/phonetic toggles) over PersonGrid.
  Selecting a row navigates to that person's detail page.

  State:
    - query — current search text (bound to SearchBox).
    - persons / total — current result page and hit count.
    - loading / error — request lifecycle.
    - fuzzy / phonetic — search-mode toggles passed to the API.
-->
<script lang="ts">
    import { page } from "$app/state";
    import { goto } from "$app/navigation";
    import SearchBox from "#lib/components/SearchBox.svelte";
    import PersonGrid from "#lib/components/PersonGrid.svelte";
    import { PersonRepository } from "#lib/api/persons.js";
    import { t } from "#lib/i18n.svelte.js";
    import type { Person } from "#lib/api/types.js";

    let query = $state("");
    let persons = $state<Person[]>([]);
    let next = $state<string | null>(null);
    let loading = $state(false);
    let loadingMore = $state(false);
    let error = $state<string | null>(null);
    let fuzzy = $state(true);
    let phonetic = $state(false);

    const repo = PersonRepository.withFetch();

    // Run a search (or list all when empty) and fold the result into the grid
    // state. On error, clear the grid so stale results aren't shown alongside
    // the error banner.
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
            persons = res.items;
            next = res.next;
        } catch (err) {
            error = err instanceof Error ? err.message : String(err);
            persons = [];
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
            persons = [...persons, ...res.items];
            next = res.next;
        } catch (err) {
            error = err instanceof Error ? err.message : String(err);
        } finally {
            loadingMore = false;
        }
    }

    // Navigate to the detail page for the selected row (ignore unsaved rows).
    function openPerson(person: Person) {
        if (person.id) goto(`/persons/${person.id}`);
    }

    // Initial load: list all persons once on mount (SSR is disabled, so no
    // +page.ts load function). Runs once because it reads no reactive deps.
    $effect(() => {
        // Site-wide search (PickerBar) navigates here as `?<terms>`.
        const q = decodeURIComponent(page.url.search.slice(1));
        query = q;
        void runSearch(q);
    });
</script>

<svelte:head><title>{t("persons.head.title")}</title></svelte:head>

<header class="row" style="justify-content: space-between">
    <h1>{t("persons.title")}</h1>
    <a href="/persons/new" class="button primary">{t("persons.new")}</a>
</header>

<section class="surface stack">
    <SearchBox
        bind:value={query}
        placeholder={t("persons.searchPlaceholder")}
        onsearch={runSearch}
    />
    <div class="row small">
        <label>
            <input type="checkbox" bind:checked={fuzzy} />
            {t("persons.fuzzy")}
        </label>
        <label>
            <input type="checkbox" bind:checked={phonetic} />
            {t("persons.phonetic")}
        </label>
        <span class="muted" style="margin-left: auto">
            {loading
                ? t("persons.loading")
                : `${persons.length}${next ? "+" : ""} ${persons.length === 1 && !next ? t("persons.recordCount.one") : t("persons.recordCount.other")}`}
        </span>
    </div>
    {#if error}
        <div class="banner error">{error}</div>
    {/if}
    <PersonGrid {persons} onselect={openPerson} />
    {#if next}
        <div class="row">
            <button
                type="button"
                onclick={() => void loadMore()}
                disabled={loadingMore}
            >
                {loadingMore ? t("persons.loading") : t("list.more")}
            </button>
        </div>
    {/if}
</section>
