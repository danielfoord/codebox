import { describe, expect, it } from 'vite-plus/test';

import { MAX_FILES, validatePath, Workspace, type ProjectFile } from './workspace.svelte';

const starter: ProjectFile[] = [
    { path: 'src/main.rs', content: 'fn main() {}\n' },
    { path: 'Cargo.toml', content: '[package]\n' },
];

function memoryStorage(): Storage {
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

describe('validatePath', () => {
    it('accepts nested Rust modules under src/', () => {
        expect(validatePath('src/utils/math.rs', [])).toBeNull();
    });

    it.each([
        ['main.rs', 'Files must be .rs files under src/'],
        ['src/notes.txt', 'Files must be .rs files under src/'],
        ['src/../evil.rs', 'Use Rust module names: letters, digits and _'],
        ['src/my-mod.rs', 'Use Rust module names: letters, digits and _'],
        ['src/1st.rs', 'Use Rust module names: letters, digits and _'],
    ])('rejects %s', (path, message) => {
        expect(validatePath(path, [])).toBe(message);
    });

    it('rejects duplicates and enforces the file limit', () => {
        expect(validatePath('src/main.rs', ['src/main.rs'])).toBe('src/main.rs already exists');
        const full = Array.from({ length: MAX_FILES }, (_, i) => `src/m${i}.rs`);
        expect(validatePath('src/extra.rs', full)).toMatch(/at most/);
    });
});

describe('Workspace', () => {
    it('opens src/main.rs first and starts clean', () => {
        const workspace = new Workspace(null, starter, memoryStorage());
        expect(workspace.active).toBe('src/main.rs');
        expect(workspace.tabs).toEqual(['src/main.rs']);
        expect(workspace.hasChanges).toBe(false);
    });

    it('tracks dirty files', () => {
        const workspace = new Workspace(null, starter, memoryStorage());
        workspace.update('src/main.rs', 'fn main() { todo!() }\n');
        expect(workspace.isDirty('src/main.rs')).toBe(true);
        expect(workspace.isDirty('Cargo.toml')).toBe(false);
        expect(workspace.hasChanges).toBe(true);
    });

    it('creates, renames and removes files, keeping tabs in step', () => {
        const workspace = new Workspace(null, starter, memoryStorage());
        expect(workspace.create('src/util.rs')).toBeNull();
        expect(workspace.active).toBe('src/util.rs');

        expect(workspace.rename('src/util.rs', 'src/helpers.rs')).toBeNull();
        expect(workspace.tabs).toEqual(['src/main.rs', 'src/helpers.rs']);
        expect(workspace.active).toBe('src/helpers.rs');

        expect(workspace.remove('src/helpers.rs')).toBeNull();
        expect(workspace.paths).toEqual(['src/main.rs', 'Cargo.toml']);
        expect(workspace.active).toBe('src/main.rs');
    });

    it('protects required files', () => {
        const workspace = new Workspace(null, starter, memoryStorage());
        expect(workspace.remove('src/main.rs')).toBe("src/main.rs can't be deleted");
        expect(workspace.rename('Cargo.toml', 'src/cargo.rs')).toBe("Cargo.toml can't be renamed");
    });

    it('activates the neighbouring tab when closing the active one', () => {
        const workspace = new Workspace(null, starter, memoryStorage());
        workspace.open('Cargo.toml');
        workspace.close('Cargo.toml');
        expect(workspace.active).toBe('src/main.rs');
        workspace.close('src/main.rs');
        expect(workspace.active).toBeNull();
    });

    it('restores drafts from storage and discards them', () => {
        const storage = memoryStorage();
        const first = new Workspace('abc', starter, storage);
        first.create('src/util.rs');
        first.update('src/util.rs', 'pub fn x() {}\n');
        first.persist();

        const restored = new Workspace('abc', starter, storage);
        expect(restored.paths).toContain('src/util.rs');
        expect(restored.active).toBe('src/util.rs');

        restored.discardDraft();
        expect(restored.paths).toEqual(['src/main.rs', 'Cargo.toml']);
        expect(new Workspace('abc', starter, storage).hasChanges).toBe(false);
    });

    it('keeps drafts per project', () => {
        const storage = memoryStorage();
        const a = new Workspace('a', starter, storage);
        a.update('src/main.rs', 'changed');
        a.persist();
        expect(new Workspace('b', starter, storage).hasChanges).toBe(false);
    });

    it('clears storage when changes are undone', () => {
        const storage = memoryStorage();
        const workspace = new Workspace(null, starter, storage);
        workspace.update('src/main.rs', 'changed');
        workspace.persist();
        workspace.update('src/main.rs', starter[0].content);
        workspace.persist();
        expect(storage.length).toBe(0);
    });

    it('applies outside edits only to files unchanged since they were sent', () => {
        const workspace = new Workspace(null, starter, memoryStorage());
        const sent = workspace.files.map((file) => ({ ...file }));
        const [first, second] = sent;
        workspace.update(second.path, `${second.content}// edited while formatting\n`);

        const applied = workspace.applyEdits(
            [
                { path: first.path, content: 'formatted first\n' },
                { path: second.path, content: 'formatted second\n' },
                { path: 'src/gone.rs', content: 'ignored\n' },
            ],
            sent,
        );

        expect(applied).toEqual([first.path]);
        expect(workspace.file(first.path)?.content).toBe('formatted first\n');
        expect(workspace.file(second.path)?.content).toContain('edited while formatting');
    });

    it('counts the project size in UTF-8 bytes', () => {
        const workspace = new Workspace(null, [{ path: 'src/main.rs', content: 'fn main() {} // é' }], memoryStorage());
        expect(workspace.bytes).toBe(18);
    });
});
