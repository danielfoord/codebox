import inertia from '@inertiajs/vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import laravel from 'laravel-vite-plugin';
import { defineConfig, lazyPlugins } from 'vite-plus';
import { playwright } from 'vite-plus/test/browser-playwright';

const UNIT_TESTS = 'resources/js/**/*.test.ts';
/**
 * Components, and code with runes that has effects, are tested in Chrome: in Node, Vite compiles Svelte for the
 * server, where effects never run.
 */
const BROWSER_TESTS = 'resources/js/**/*.svelte.test.ts';

export default defineConfig({
    lint: {
        ignorePatterns: ['public/**', 'bootstrap/ssr/**', 'storage/**', 'target/**'],
        options: { denyWarnings: true, typeAware: true, typeCheck: true },
        rules: {
            // Name the shape instead: a named interface, annotated where the data enters.
            'typescript/no-restricted-types': [
                'error',
                { types: { unknown: 'Don’t use `unknown`: declare a named interface or type for the value instead.' } },
            ],
        },
    },
    fmt: {
        printWidth: 120,
        tabWidth: 4,
        singleQuote: true,
        ignorePatterns: ['**/*.md', 'resources/views/**'],
    },
    plugins: lazyPlugins(() => [
        // Unit tests only need Svelte; laravel-vite-plugin also refuses to start a dev server when CI is set.
        ...(process.env.VITEST
            ? []
            : [
                  laravel({
                      input: 'resources/js/app.ts',
                      refresh: ['resources/views/**'],
                      // The Rust server uses HTTP by default.
                      detectTls: false,
                  }),
                  inertia(),
              ]),
        svelte(),
        tailwindcss(),
    ]),
    test: {
        projects: [
            { extends: true, test: { name: 'unit', include: [UNIT_TESTS], exclude: [BROWSER_TESTS] } },
            {
                extends: true,
                // Bundled before the first test, not discovered mid-run: a reload then would break the run.
                optimizeDeps: { include: ['bits-ui'] },
                test: {
                    name: 'browser',
                    include: [BROWSER_TESTS],
                    browser: {
                        enabled: true,
                        headless: true,
                        // Google Chrome, as the end-to-end tests use: CI's runners have it, so there's nothing to install.
                        provider: playwright({ launchOptions: { channel: 'chrome' } }),
                        instances: [{ browser: 'chromium' }],
                    },
                },
            },
        ],
    },
    // rust-analyzer's worker loads its wasm bindings with a dynamic import, which needs a module worker.
    worker: { format: 'es' },
    server: {
        host: 'localhost',
        // The app writes to storage/ and Cargo to target/: neither is a change to the frontend.
        watch: { ignored: ['**/storage/**', '**/target/**'] },
    },
});
