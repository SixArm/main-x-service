// Folder detail (`/folders/[id]`) load function.
//
// Loads one folder and its complete move history in parallel. Returned
// as page data (not cached). 404 if the folder is unknown, else 503.

import { api, ApiError } from '#lib/api/client.js';
import { error } from '@sveltejs/kit';

export async function load({ fetch, params }) {
    try {
        const [folder, history] = await Promise.all([
            api.folders.show(params.id, { fetch }),
            api.folders.history(params.id, { fetch }),
        ]);
        // `page.data.title` convention (see `../../+layout.svelte`).
        return {
            folder,
            history: history.items,
            historyTruncated: history.truncated,
            title: `${folder.title} · Case Tracking`,
        };
    } catch (e) {
        if (e instanceof ApiError && e.status === 404) {
            error(404, 'Folder not found');
        }
        error(503, (e as Error).message);
    }
}
