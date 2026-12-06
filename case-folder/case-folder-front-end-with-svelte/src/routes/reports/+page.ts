// Reports (`/reports`) load function.
//
// Fetches stats, places, folders, moves, and volumes in one parallel
// batch and returns them as page data (the reports page computes derived
// metrics locally, so nothing is cached). 503 on failure.

import { api } from '#lib/api/client.js';
import { error } from '@sveltejs/kit';

export async function load({ fetch }) {
    try {
        const [stats, places, folders, moves, volumes] = await Promise.all([
            api.stats({ fetch }),
            api.places.list({}, { fetch }),
            api.folders.list({}, { fetch }),
            api.moves.list({}, { fetch }),
            api.volumes.list({}, { fetch }),
        ]);
        // `page.data.title` convention (see `../+layout.svelte`).
        return {
            stats,
            cabinets: places.cabinets,
            folders: folders.items,
            moves: moves.items,
            historyTruncated: stats.historyTruncated || moves.truncated,
            volumes: volumes.items,
            title: 'Reports · Case Tracking',
        };
    } catch (e) {
        error(503, (e as Error).message);
    }
}
