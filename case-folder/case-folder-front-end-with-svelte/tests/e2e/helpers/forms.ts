// Form-field selectors.
//
// Locates a field by its label text and returns the control inside it.
// Written when case-folder's own copy of `Field` left the label unlinked
// from its control; Lily's `Field` (0.18+) passes the id to the control,
// so `page.getByLabel(...)` now works too.

import type { Page, Locator } from '@playwright/test';

export function fieldControl(page: Page, labelText: string): Locator {
    return page
        .locator('.field', { hasText: labelText })
        .locator('input, textarea, select')
        .first();
}
