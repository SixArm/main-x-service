import { describe, expect, it } from 'vitest';
import { magicLinkEnabled } from './magic-link';

describe('magicLinkEnabled', () => {
    it('is on unless the value is false', () => {
        for (const on of [undefined, '', 'true', '1', 'yes']) {
            expect(magicLinkEnabled(on)).toBe(true);
        }
        for (const off of ['false', 'FALSE', ' false ']) {
            expect(magicLinkEnabled(off)).toBe(false);
        }
    });
});
