import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, cleanup, fireEvent } from '@testing-library/svelte';
import { tick } from 'svelte';

vi.mock('$app/env/public', () => ({
    PUBLIC_MAGIC_LINK_SIGNIN_ENABLED: 'true',
    PUBLIC_OIDC_SIGNIN_ENABLED: 'false',
}));

afterEach(cleanup);

// The email field uses Lily's `Field`, which (since 0.18) hands its id,
// description ids and invalid state to the control. case-folder's own copy
// of `Field` left the label unlinked; these pin the wiring.
describe('/login email field', () => {
    it('links the label to the input and says it is required in words', async () => {
        const { default: Page } = await import('./+page.svelte');
        const { container } = render(Page);
        const label = container.querySelector(
            '.field-label',
        ) as HTMLLabelElement;
        const input = container.querySelector(
            'input[type="email"]',
        ) as HTMLInputElement;
        expect(label.htmlFor).not.toBe('');
        expect(input.id).toBe(label.htmlFor);
        expect(label.querySelector('.field-required')?.textContent).toBe(
            '(required)',
        );
        expect(label.textContent).not.toContain('*');
    });

    it('describes the input by its error, with a prefix read before it', async () => {
        const { default: Page } = await import('./+page.svelte');
        const { container } = render(Page);
        const form = container.querySelector('form') as HTMLFormElement;
        await fireEvent.submit(form);
        await tick();
        const input = container.querySelector(
            'input[type="email"]',
        ) as HTMLInputElement;
        const error = container.querySelector('.field-error') as HTMLElement;
        expect(error).not.toBeNull();
        expect(input.getAttribute('aria-describedby')).toBe(error.id);
        expect(input.getAttribute('aria-invalid')).toBe('true');
        expect(error.querySelector('.field-error-prefix')?.textContent).toBe(
            'Error:',
        );
    });
});
