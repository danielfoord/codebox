/**
 * For TypeScript without Svelte's help, which is the linter's type-aware pass: a component imported from a .ts
 * file (a component test) is some component. svelte-check, which runs in CI too, resolves each import to the real
 * component instead, so props and exports are still checked there.
 */
declare module '*.svelte' {
    import type { Component } from 'svelte';

    // oxlint-disable-next-line typescript/no-explicit-any -- any component, whatever its props and exports
    const component: Component<any, any>;
    export default component;
}
