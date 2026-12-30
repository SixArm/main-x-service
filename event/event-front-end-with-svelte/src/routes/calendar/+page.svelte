<!--
  Calendar route (`/calendar`) — Event records' time windows in the
  SVAR Calendar (month/week/day). Dragging an event to a new slot
  writes the change back through the normal update endpoint, so the
  calendar is a scheduling surface, not a copy of the truth. It loads
  one page of events, and a notice says so when more exist.
-->
<script lang="ts">
    import { onMount } from "svelte";
    import { goto } from "$app/navigation";
    import { Calendar as SvarCalendar, Willow } from "@svar-ui/svelte-calendar";
    import type { CalendarInstanceApi } from "@svar-ui/svelte-calendar";
    import { EventRepository } from "#lib/api/events.js";
    import type { Event as DomainEvent } from "#lib/api/types.js";
    import { t } from "#lib/i18n.svelte.js";
    import { optionalProps } from "#lib/svar.js";

    const Calendar = optionalProps(SvarCalendar);

    const repo = EventRepository.withFetch();

    let domainEvents = $state<DomainEvent[]>([]);
    let truncated = $state(false);
    let loading = $state(true);
    let error = $state<string | null>(null);

    async function load() {
        try {
            const res = await repo.search({ q: "*", limit: 200 });
            domainEvents = res.items;
            // One page, not everything: `total` counts only the rows on
            // it, so what says there are more is `next`.
            truncated = res.next !== null;
        } catch (err) {
            error = err instanceof Error ? err.message : String(err);
        } finally {
            loading = false;
        }
    }

    onMount(load);

    // Map domain events to SVAR calendar events. An event with no end
    // date renders as a one-hour slot.
    //
    // All-day events need their own end-date rule: `@svar-ui/calendar-store`
    // requires an all-day event's `end` to be strictly *after* `start`
    // (`!(e.end > start)` silently drops the event — confirmed against the
    // compiled library source). `all_day` is an independent bool on the
    // domain model (agents/models.md), not a promise that `end_date` is a
    // day past `start_date` — a same-day all-day event routinely arrives
    // with `end_date` equal to `start_date`, or absent entirely, and both
    // were being passed straight through, so this calendar has never shown
    // a single-day all-day event (the same bug class worker-front-end's
    // `/expiry` calendar had — WEB-6-adjacent). The fix computes the
    // exclusive end as one calendar day past the *later* of `start_date`'s
    // and `end_date`'s day, so a same-day event gets a one-day span and a
    // genuinely multi-day all-day event keeps its full width.
    function startOfDay(d: Date): Date {
        return new Date(d.getFullYear(), d.getMonth(), d.getDate());
    }

    const calendarEvents = $derived(
        domainEvents
            .filter((e) => e.id && e.start_date)
            .map((e) => {
                const start = new Date(e.start_date);
                let end: Date;
                if (e.all_day) {
                    const startDay = startOfDay(start);
                    const endDay = e.end_date
                        ? startOfDay(new Date(e.end_date))
                        : startDay;
                    const lastDay =
                        endDay.getTime() > startDay.getTime()
                            ? endDay
                            : startDay;
                    end = new Date(
                        lastDay.getFullYear(),
                        lastDay.getMonth(),
                        lastDay.getDate() + 1,
                    );
                } else {
                    end = e.end_date
                        ? new Date(e.end_date)
                        : new Date(start.getTime() + 60 * 60 * 1000);
                }
                return {
                    id: e.id ?? "",
                    start,
                    end,
                    text: e.name,
                    allDay: e.all_day ?? false,
                };
            }),
    );

    // Drag-to-reschedule: write the new window back via the normal
    // update endpoint (full-DTO PUT), then reload the truth. Failures
    // reload too, so the board never drifts from the service.
    function init(api: CalendarInstanceApi) {
        api.on("update-event", (raw) => {
            const ev = raw as {
                id: string | number;
                event: { start?: Date; end?: Date };
            };
            const found = domainEvents.find((d) => d.id === String(ev.id));
            if (!found || !ev.event.start) return;
            const updated: DomainEvent = {
                ...found,
                start_date: ev.event.start.toISOString(),
                end_date: ev.event.end
                    ? ev.event.end.toISOString()
                    : found.end_date,
            };
            void repo
                .update(String(ev.id), updated)
                .catch((err) => {
                    error = err instanceof Error ? err.message : String(err);
                })
                .finally(load);
        });
        api.on("select-event", (raw) => {
            const ev = raw as { id: string | number | null };
            if (ev.id) void goto(`/events/${ev.id}`);
        });
    }
</script>

<svelte:head><title>{t("nav.calendar")} — Main X</title></svelte:head>

<h1>{t("nav.calendar")}</h1>

{#if loading}
    <p>{t("detail.loading")}</p>
{:else if error}
    <p class="error" role="alert">{error}</p>
{:else}
    {#if truncated}
        <p class="truncation-notice" data-testid="calendar-truncation-notice">
            {t("calendar.truncationNotice").replace(
                "{shown}",
                String(domainEvents.length),
            )}
        </p>
    {/if}
    <div class="calendar-wrap" data-testid="event-calendar">
        <Willow fonts={false}>
            <Calendar events={calendarEvents} view="month" {init} />
        </Willow>
    </div>
{/if}

<style>
    .calendar-wrap {
        height: 640px;
    }

    .truncation-notice {
        color: var(--mxi-color-muted, #666);
        font-size: 0.9em;
    }
</style>
