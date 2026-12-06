// Response headers and policy (AUD-M4).

import { describe, expect, it } from 'vitest';
import { contentSecurityPolicy } from './security-headers';
import { handle } from '../hooks.server';

describe('security headers', () => {
    it('are set on every server response', async () => {
        const response = await handle({
            event: {} as never,
            resolve: async () => new Response('ok'),
        });
        expect(response.headers.get('x-frame-options')).toBe('DENY');
        expect(response.headers.get('x-content-type-options')).toBe('nosniff');
        expect(response.headers.get('referrer-policy')).toBe('same-origin');
    });

    it('forbid framing and plugins', () => {
        const { directives } = contentSecurityPolicy();
        expect(directives['frame-ancestors']).toEqual(['none']);
        expect(directives['object-src']).toEqual(['none']);
        expect(directives['script-src']).toEqual(['self']);
    });

    it('let the browser reach a separate API origin when one is configured', () => {
        const { directives } = contentSecurityPolicy(
            'https://api.example.test/v',
        );
        expect(directives['connect-src']).toEqual([
            'self',
            'https://api.example.test',
        ]);
        expect(contentSecurityPolicy().directives['connect-src']).toEqual([
            'self',
        ]);
    });
});
