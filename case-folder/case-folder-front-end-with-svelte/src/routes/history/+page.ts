// Move history (`/history`) load function.
//
// Reads the optional `q` filter from the URL (shareable/bookmarkable),
// fetches the matching move-event log, hydrates the cache, and echoes
// the query back to the page. 503 on failure.

import { api } from '#lib/api/client.js';
import { cache } from '#lib/store/cache.svelte.js';
import { error } from '@sveltejs/kit';

export async function load({ fetch, url }) {
    const q = url.searchParams.get('q') ?? '';
    try {
        const list = await api.moves.list({ q }, { fetch });
        cache.setMoves(list.items);
        // `page.data.title` convention (see `../+layout.svelte`).
        return {
            query: q,
            historyTruncated: list.truncated,
            title: 'Move history · Case Tracking',
        };
    } catch (e) {
        error(503, (e as Error).message);
    }
}
