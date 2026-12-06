import adapter from '@sveltejs/adapter-auto';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig, loadEnv } from 'vite';
import { contentSecurityPolicy } from './src/lib/security-headers.ts';

// Proxy the API to the case-folder service so the browser sees a single origin and
// the HttpOnly session cookie is first-party (see spec/auth.md). Override
// the target with CASE_FOLDER_API_URL.
const apiTarget = process.env.CASE_FOLDER_API_URL || 'http://localhost:5150';

export default defineConfig(({ mode }) => ({
    plugins: [
        sveltekit({
            preprocess: vitePreprocess(),
            adapter: adapter(),
            csp: contentSecurityPolicy(
                loadEnv(mode, process.cwd(), 'VITE_').VITE_API_BASE_URL
            )
        })
    ],
    server: {
        proxy: {
            '/api': { target: apiTarget, changeOrigin: true },
            '/healthz': { target: apiTarget, changeOrigin: true }
        }
    }
}));
