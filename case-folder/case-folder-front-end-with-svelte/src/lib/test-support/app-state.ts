// Test stub for SvelteKit's `$app/state` virtual module. The unit-test
// vitest config (plain svelte plugin) aliases `$app/state` here so a layout
// render does not require the SvelteKit plugin. `page.url` and `page.data`
// are read; a test sets `data` before rendering.
export const page = {
    url: new URL('http://localhost/'),
    data: {} as Record<string, unknown>,
};
