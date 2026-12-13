import type { ProjectFile } from '../lib/workspace.svelte';

/** A small project: what the editor starts with, minus the module. */
export const starter: ProjectFile[] = [
    { path: 'src/main.rs', content: 'fn main() {}\n' },
    { path: 'Cargo.toml', content: '[package]\n' },
];

/** `Storage` in memory, so tests neither share nor leave drafts and preferences. */
export function memoryStorage(): Storage {
    const items = new Map<string, string>();
    return {
        get length() {
            return items.size;
        },
        clear: () => items.clear(),
        getItem: (key) => items.get(key) ?? null,
        key: (index) => [...items.keys()][index] ?? null,
        removeItem: (key) => void items.delete(key),
        setItem: (key, value) => void items.set(key, value),
    };
}
