<!--
  Courses list (route "/courses") — search box + checkbox toggles over
  a CourseGrid. Loads all courses on mount and re-queries on each
  search submit; selecting a grid row navigates to that course's
  detail page.

  Reactive state:
    - query / fuzzy — search inputs.
    - courses / total — last result set and its count.
    - loading / error — request status.
-->
<script lang="ts">
    import { untrack } from "svelte";
    import { page } from "$app/state";
    import { goto } from "$app/navigation";
    import SearchBox from "#lib/components/SearchBox.svelte";
    import CourseGrid from "#lib/components/CourseGrid.svelte";
    import { CourseRepository } from "#lib/api/courses.js";
    import type { Course } from "#lib/api/types.js";
    import { t, translate, i18n } from "#lib/i18n.svelte.js";

    let query = $state("");
    let courses = $state<Course[]>([]);
    let next = $state<string | null>(null);
    let loading = $state(false);
    let loadingMore = $state(false);
    let error = $state<string | null>(null);
    let fuzzy = $state(true);

    const repo = CourseRepository.withFetch();

    // Counts searches, to discard an answer a later one has replaced.
    let latest = 0;

    // Run a search and update state; clears results on error.
    async function runSearch(q: string) {
        const mine = ++latest;
        loading = true;
        error = null;
        next = null;
        loadingMore = false;
        try {
            // The service falls back to `list` when `q` is empty,
            // which is the "show all" behaviour this page wants on
            // initial load. Sending `"*"` would hit the Tantivy
            // search path with a literal `*` term and return zero
            // hits.
            const res = await repo.search({ q: q.trim(), limit: 50, fuzzy });
            if (mine !== latest) return;
            courses = res.items;
            next = res.next;
        } catch (err) {
            if (mine !== latest) return;
            error = err instanceof Error ? err.message : String(err);
            courses = [];
        } finally {
            if (mine === latest) loading = false;
        }
    }

    // Append the page the last response named.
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
            const held = new Set(courses.map((r) => r.id));
            courses = [...courses, ...res.items.filter((r) => !held.has(r.id))];
            next = res.next;
        } catch (err) {
            if (mine !== latest) return;
            error = err instanceof Error ? err.message : String(err);
        } finally {
            if (mine === latest) loadingMore = false;
        }
    }

    // Navigate to the detail page for a selected grid row.
    function openCourse(course: Course) {
        if (course.id) goto(`/courses/${course.id}`);
    }

    // Initial load: empty query ⇒ "show all" (see runSearch above).
    $effect(() => {
        // Site-wide search (PickerBar) navigates here as `?<terms>`.
        const q = decodeURIComponent(page.url.search.slice(1));
        query = q;
        // The toggle is not a dependency: running again for it would put
        // back these terms over a search typed since.
        untrack(() => void runSearch(q));
    });
</script>

<svelte:head><title>Courses · Course Service</title></svelte:head>

<header class="row" style="justify-content: space-between">
    <h1>{t("courses.title")}</h1>
    <a href="/courses/new" class="button primary">{t("courses.new")}</a>
</header>

<section class="surface stack">
    <SearchBox
        bind:value={query}
        placeholder={t("courses.searchPlaceholder")}
        onsearch={runSearch}
    />
    <div class="row small">
        <label>
            <input type="checkbox" bind:checked={fuzzy} />
            {t("courses.fuzzy")}
        </label>
        <span class="muted" style="margin-left: auto">
            {loading
                ? t("courses.loading")
                : translate(
                      courses.length === 1 && !next
                          ? "courses.recordCount.one"
                          : "courses.recordCount.other",
                      i18n.locale,
                  ).replace("{n}", `${courses.length}${next ? "+" : ""}`)}
        </span>
    </div>
    {#if error}
        <div class="banner error">{error}</div>
    {/if}
    <CourseGrid {courses} onselect={openCourse} />
    {#if next}
        <div class="row">
            <button
                type="button"
                onclick={() => void loadMore()}
                disabled={loadingMore}
            >
                {loadingMore ? t("courses.loading") : t("list.more")}
            </button>
        </div>
    {/if}
</section>
