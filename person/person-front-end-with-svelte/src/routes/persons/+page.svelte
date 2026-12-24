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
    import { untrack } from "svelte";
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

    // Counts searches, to discard an answer a later one has replaced.
    let latest = 0;

    // Run a search (or list all when empty) and fold the result into the grid
    // state. On error, clear the grid so stale results aren't shown alongside
    // the error banner.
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
            persons = res.items;
            next = res.next;
        } catch (err) {
            if (mine !== latest) return;
            error = err instanceof Error ? err.message : String(err);
            persons = [];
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
            const held = new Set(persons.map((r) => r.id));
            persons = [...persons, ...res.items.filter((r) => !held.has(r.id))];
            next = res.next;
        } catch (err) {
            if (mine !== latest) return;
            error = err instanceof Error ? err.message : String(err);
        } finally {
            if (mine === latest) loadingMore = false;
        }
    }

    // Navigate to the detail page for the selected row (ignore unsaved rows).
    function openPerson(person: Person) {
        if (person.id) goto(`/persons/${person.id}`);
    }

    // Initial load: list all persons on mount (SSR is disabled, so no +page.ts
    // load function). Runs again only when the URL's terms change.
    $effect(() => {
        // Site-wide search (PickerBar) navigates here as `?<terms>`.
        const q = decodeURIComponent(page.url.search.slice(1));
        query = q;
        // The toggles are not dependencies: running again for one would put
        // back these terms over a search typed since.
        untrack(() => void runSearch(q));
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
