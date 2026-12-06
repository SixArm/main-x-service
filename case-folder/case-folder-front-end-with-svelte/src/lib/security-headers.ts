// Content security policy and response headers for every page (AUD-M4).
// `vite.config.ts` hands the policy to SvelteKit, which adds a nonce for its
// own inline script; `hooks.server.ts` sets the other headers.

/** The policy. `apiBaseUrl` is the API origin when it is not this one. */
export function contentSecurityPolicy(apiBaseUrl?: string) {
    return {
        mode: 'auto' as const,
        directives: {
            'default-src': ['self' as const],
            'script-src': ['self' as const],
            // Components and the data widgets set `style` attributes.
            'style-src': ['self' as const, 'unsafe-inline' as const],
            'font-src': ['self' as const, 'data:' as const],
            // Records may point at pictures hosted elsewhere.
            'img-src': [
                'self' as const,
                'data:' as const,
                'blob:' as const,
                'https:' as const,
            ],
            // The browser calls the service through this origin unless
            // `VITE_API_BASE_URL` says otherwise.
            'connect-src': apiBaseUrl
                ? [
                      'self' as const,
                      new URL(apiBaseUrl).origin as `https://${string}`,
                  ]
                : ['self' as const],
            'object-src': ['none' as const],
            'base-uri': ['self' as const],
            'form-action': ['self' as const],
            'frame-ancestors': ['none' as const],
        },
    };
}

/** Headers set on every response from the server. */
export const SECURITY_HEADERS: Record<string, string> = {
    'x-frame-options': 'DENY',
    'x-content-type-options': 'nosniff',
    // Not `no-referrer`, which makes form posts send `Origin: null`. This
    // still keeps `/verify?token=…` from every other origin.
    'referrer-policy': 'same-origin',
};

/** `response` with {@link SECURITY_HEADERS} set. */
export function withSecurityHeaders(response: Response): Response {
    for (const [name, value] of Object.entries(SECURITY_HEADERS)) {
        response.headers.set(name, value);
    }
    return response;
}
