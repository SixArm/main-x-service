import { describe, expect, it } from 'vitest';
import { contentSecurityPolicy } from './security-headers';

// AUD-M9: the data widgets' icons and fonts come from this app, so no
// third party sees a visitor's address.
const sources = import.meta.glob('../**/*.svelte', {
    query: '?raw',
    import: 'default',
    eager: true,
}) as Record<string, string>;
const shell = import.meta.glob('../app.html', {
    query: '?raw',
    import: 'default',
    eager: true,
}) as Record<string, string>;
const assets = Object.keys(import.meta.glob('../../static/svar/**/*'));

describe('self-hosted widget assets', () => {
    it('allows no third-party style or font origin', () => {
        const { directives } = contentSecurityPolicy();
        for (const name of ['default-src', 'style-src', 'font-src'] as const) {
            const hosts = directives[name].filter((source) =>
                /[./]/.test(source),
            );
            expect(hosts, name).toEqual([]);
        }
    });

    it('tells every widget theme not to load from the vendor', () => {
        // The names each file imports a theme under, aliases included.
        const themes = Object.entries(sources).flatMap(([file, text]) =>
            [...text.matchAll(/import\s*\{([^}]*)\}\s*from\s*["']@svar-ui\//g)]
                .flatMap(([, names]) =>
                    names
                        .split(',')
                        .map((name) => name.trim().split(/\s+as\s+/)),
                )
                .filter(([name]) => /^(Willow|WillowDark|Material)$/.test(name))
                .flatMap(([name, alias]) => [
                    ...text.matchAll(
                        new RegExp(
                            `<${alias ?? name}(?![A-Za-z0-9])[^>]*>`,
                            'g',
                        ),
                    ),
                ])
                .map(([tag]) => `${file}: ${tag}`),
        );
        expect(themes.length).toBeGreaterThan(0);
        expect(themes.filter((tag) => !tag.includes('fonts={false}'))).toEqual(
            [],
        );
    });

    it('serves and links the icon and text fonts', () => {
        const html = Object.values(shell).join('');
        for (const sheet of ['svar/wx-icons.css', 'svar/open-sans.css']) {
            expect(html).toContain(sheet);
            expect(assets.some((file) => file.endsWith(sheet))).toBe(true);
        }
        for (const font of ['wx-icons.woff2', 'open-sans/regular.woff2']) {
            expect(assets.some((file) => file.endsWith(font))).toBe(true);
        }
    });
});
