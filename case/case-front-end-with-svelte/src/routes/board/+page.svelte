<!--
  Status board route (`/board`) — cases as SVAR Kanban cards, one
  column per unit lifecycle status. Dragging a card to another column
  writes the status change through the normal update endpoint (a full
  Case PUT), then reloads the truth. Cases with any other status sit in
  one extra column, which takes no moves in or out.

  The list endpoint returns `{pid, title}` refs, so the board loads
  the full records behind one page of them — fine at demo scale; a
  status-bearing list endpoint is the optimisation seam. A notice says
  so when more cases exist than the board shows.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { Kanban as SvarKanban, Willow, getCardShape } from "@svar-ui/svelte-kanban";
  import type { KanbanInstanceApi } from "@svar-ui/svelte-kanban";
  import { CaseRepository } from "#lib/api/cases.js";
  import type { Case } from "#lib/api/types.js";
  import { t } from "#lib/i18n.svelte.js";
  import { optionalProps } from "#lib/svar.js";

  const Kanban = optionalProps(SvarKanban);

  const repo = CaseRepository.withFetch();

  /** Cases on the board; each costs a request of its own. */
  const BOARD_LIMIT = 100;

  /** The statuses with a column of their own. */
  const STATUSES = [
    "Open",
    "InProgress",
    "Pending",
    "OnHold",
    "Resolved",
    "Closed",
  ] as const;

  /** The column for every other case: a `Custom` status, `Rejected`,
   * `Withdrawn`, or none. It is not a status, so it is never written. */
  const OTHER = "other";

  /** The column a case belongs in. */
  function columnOf(record: Case): string {
    return STATUSES.find((s) => s === record.status) ?? OTHER;
  }

  /** A case's status as text; blank when it has none. */
  function statusText(status: Case["status"]): string {
    return typeof status === "object" ? (status?.Custom ?? "") : (status ?? "");
  }

  let cases = $state<Map<string, Case>>(new Map());
  let truncated = $state(false);
  let loading = $state(true);
  let error = $state<string | null>(null);

  async function load() {
    try {
      const refs = await repo.listPage({ limit: BOARD_LIMIT });
      const full = await Promise.all(refs.items.map((r) => repo.get(r.pid)));
      const loaded = new Map<string, Case>();
      refs.items.forEach((r, i) => {
        const record = full[i];
        if (record) loaded.set(r.pid, record);
      });
      cases = loaded;
      truncated = refs.next !== null;
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      loading = false;
    }
  }

  onMount(load);

  const cards = $derived(
    [...cases.entries()].map(([pid, c]) => {
      const column = columnOf(c);
      // The extra column's heading does not say what the status is.
      const status = column === OTHER ? statusText(c.status) : "";
      return {
        id: pid,
        label: c.title,
        description: [c.case_number, status].filter(Boolean).join(" · "),
        status: column,
      };
    }),
  );

  const hasOther = $derived(cards.some((c) => c.status === OTHER));

  const columns = $derived([
    ...STATUSES.map((s): { id: string; label: string; addCard: boolean } => ({
      id: s,
      label: s,
      addCard: false,
    })),
    ...(hasOther
      ? [{ id: OTHER, label: t("board.otherStatuses"), addCard: false }]
      : []),
  ]);

  // Drag = a status transition: PUT the full record with the new
  // status, then reload the truth (a rejected transition reloads too,
  // so the board never lies).
  function init(api: KanbanInstanceApi) {
    // Refused before the board or the service hears of it: a drop on the
    // extra column names no status, and a drag out of it would overwrite one
    // the board cannot put back. A drop on the card's own column changes
    // nothing.
    api.intercept("move-card", (raw) => {
      const { id, column } = raw as {
        id: string | number;
        column?: string | number;
      };
      const record = cases.get(String(id));
      return (
        record !== undefined &&
        columnOf(record) !== OTHER &&
        column !== record.status &&
        STATUSES.some((s) => s === column)
      );
    });
    api.on("move-card", (raw) => {
      const ev = raw as { id: string | number; column?: string | number };
      const record = cases.get(String(ev.id));
      if (!record || !ev.column) return;
      const updated: Case = { ...record, status: String(ev.column) as Case["status"] };
      // The card is there already, so a drag straight back is a change too.
      // Set in place: the board needs no redraw until the reload.
      cases.set(String(ev.id), updated);
      void repo
        .update(String(ev.id), updated)
        .catch((err) => {
          error = err instanceof Error ? err.message : String(err);
        })
        .finally(load);
    });
  }
</script>

<svelte:head><title>{t("nav.board")} — Main X</title></svelte:head>

<h1>{t("nav.board")}</h1>

{#if loading}
  <p>{t("list.loading")}</p>
{:else if error}
  <p class="banner" role="alert">{error}</p>
{:else}
  {#if truncated}
    <p class="board-notice" data-testid="board-truncation-notice">
      {t("board.truncationNotice").replace("{shown}", String(cases.size))}
    </p>
  {/if}
  {#if hasOther}
    <p class="board-notice" data-testid="board-other-notice">
      {t("board.otherNotice")}
    </p>
  {/if}
  <div class="board-wrap" data-testid="case-board">
    <Willow fonts={false}>
      <Kanban
        {cards}
        {columns}
        columnAccessor="status"
        card={{ ...getCardShape(), menu: false }}
        {init}
      />
    </Willow>
  </div>
{/if}

<style>
  .board-wrap {
    height: 620px;
    overflow-x: auto;
  }

  .board-notice {
    font-size: 0.9em;
  }
</style>
