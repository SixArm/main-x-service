<!--
  Organizations index route — SVAR DataGrid index route with a FilterBar
  (client-side filtering over the loaded refs). With search terms in the
  URL the rows come from the service's search instead of its list. Row
  selection navigates to the record's detail route.
-->
<script lang="ts">
    import { goto } from "$app/navigation";
    import { page } from "$app/state";
    import { Grid as SvarGrid, Willow as GridTheme } from "@svar-ui/svelte-grid";
    import {
        FilterBar,
        Willow as FilterTheme,
        createArrayFilter,
    } from "@svar-ui/svelte-filter";
    import { OrganizationRepository } from "#lib/api/organizations.js";
    import type { OrgRef } from "#lib/api/types.js";
    import { t } from "#lib/i18n.svelte.js";
    import { optionalProps } from "#lib/svar.js";

    const Grid = optionalProps(SvarGrid);

    const repo = OrganizationRepository.withFetch();

    let items = $state<OrgRef[]>([]);
    let loading = $state(true);
    let error = $state<string | null>(null);
    // The next page's URL, from `Link: rel="next"`, or `null` on the last.
    // There is no total, so the count says "+" while more follow, and an
    // operator can tell a short list from a first page of a long one.
    let next = $state<string | null>(null);
    let loadingMore = $state(false);

    let filterRules = $state<unknown>(null);

    // Site-wide search (PickerBar) navigates here as `?<terms>`. The page
    // stays mounted from one search to the next, so follow the terms.
    const terms = $derived(decodeURIComponent(page.url.search.slice(1)).trim());

    // Discards a slow response whose terms have since been replaced.
    let latest = 0;

    async function load(q: string) {
        const mine = ++latest;
        loading = true;
        error = null;
        // The FilterBar comes back empty after a load; so must its rules.
        filterRules = null;
        try {
            const first = q ? await repo.search(q) : await repo.listPage();
            if (mine !== latest) return;
            items = first.items;
            next = first.next;
        } catch (err) {
            if (mine !== latest) return;
            error = err instanceof Error ? err.message : t("list.title");
        } finally {
            if (mine === latest) loading = false;
        }
    }

    $effect(() => {
        void load(terms);
    });

    async function loadMore() {
        if (!next || loadingMore) return;
        const mine = latest;
        loadingMore = true;
        try {
            const more = terms
                ? await repo.search(terms, next)
                : await repo.listPage({}, next);
            if (mine !== latest) return;
            // An organization created between the two fetches moves a row we
            // already hold onto this page; the grid needs each id once.
            const held = new Set(items.map((r) => r.pid));
            items = [...items, ...more.items.filter((r) => !held.has(r.pid))];
            next = more.next;
        } catch (err) {
            if (mine !== latest) return;
            error = err instanceof Error ? err.message : t("list.title");
        } finally {
            loadingMore = false;
        }
    }

    // The list endpoint returns lightweight refs, so the grid carries
    // those columns; `pid` stays a technical literal.
    const columns = $derived([
        { id: "name", header: t("form.name"), flexgrow: 1 },
        { id: "pid", header: "pid", width: 300 },
    ]);

    const rows = $derived(
        items.map((r) => ({ id: r.pid, name: r.name, pid: r.pid })),
    );

    // FilterBar over the name column (contains-match, client-side).
    const filterFields = $derived([
        { id: "name", label: t("form.name"), type: "text" },
    ]);
    const filtered = $derived(
        filterRules
            ? createArrayFilter(
                  filterRules as Parameters<typeof createArrayFilter>[0],
              )(rows)
            : rows,
    );

    // Row selection navigates to the record's detail route.
    function initGrid(api: {
        on(action: string, cb: (ev: { id: string | number }) => void): void;
    }) {
        api.on("select-row", (ev) => {
            void goto(`/${ev.id}`);
        });
    }
</script>

<svelte:head><title>{t("list.title")} — Main X</title></svelte:head>

<h1>{t("list.title")}</h1>

{#if loading}
    <p>{t("list.loading")}</p>
{:else if error}
    <p class="banner" role="alert">{error}</p>
{:else if items.length === 0 && !terms}
    <p>{t("list.empty")}</p>
{:else}
    <p class="count">{next ? `${items.length}+` : `${items.length}`}</p>
    <GridTheme fonts={false}>
      <FilterTheme fonts={false}>
        <div class="filter-wrap">
          <FilterBar
            fields={filterFields}
            onchange={({ value }: { value: unknown }) => (filterRules = value)}
          />
        </div>
        <div class="grid-wrap">
          <Grid data={filtered} {columns} select init={initGrid} />
        </div>
      </FilterTheme>
    </GridTheme>
    {#if next}
        <button type="button" onclick={loadMore} disabled={loadingMore}>
            {t("list.more")}
        </button>
    {/if}
{/if}

<style>
  .filter-wrap {
    margin-bottom: 0.5rem;
  }
  .grid-wrap {
    height: 480px;
    overflow: hidden;
  }

    /* The row count, with "+" while more pages follow, so a first page of
       a long list cannot be mistaken for a short list. */
    .count {
        margin: 0 0 0.5rem;
        opacity: 0.75;
        font-variant-numeric: tabular-nums;
    }
</style>
