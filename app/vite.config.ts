import inertia from '@inertiajs/vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import laravel from 'laravel-vite-plugin';
import { defineConfig, lazyPlugins } from 'vite-plus';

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
    // rust-analyzer's worker loads its wasm bindings with a dynamic import, which needs a module worker.
    worker: { format: 'es' },
    server: {
        host: 'localhost',
        // The app writes to storage/ and Cargo to target/: neither is a change to the frontend.
        watch: { ignored: ['**/storage/**', '**/target/**'] },
    },
});
