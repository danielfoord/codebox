import { expect, it } from 'vite-plus/test';
import { render } from 'vitest-browser-svelte';

import EditorTabs from './EditorTabs.svelte';
import { memoryStorage, starter } from '../testing/fixtures';
import { Workspace } from '../lib/workspace.svelte';

function workspace(): Workspace {
    const project = new Workspace(null, starter, memoryStorage());
    project.open('Cargo.toml');
    return project;
}

it('shows the open files, and closing the active one moves to its neighbour', async () => {
    const project = workspace();
    const screen = await render(EditorTabs, { workspace: project });
    await expect.element(screen.getByRole('tab', { name: 'Cargo.toml' })).toHaveAttribute('aria-selected', 'true');

    await screen.getByRole('button', { name: 'Close Cargo.toml' }).click();
    await expect.element(screen.getByRole('tab', { name: 'Cargo.toml' })).not.toBeInTheDocument();
    expect(project.active).toBe('src/main.rs');
});

it('marks unsaved files', async () => {
    const project = workspace();
    project.update('src/main.rs', 'fn main() { 1 }\n');
    const screen = await render(EditorTabs, { workspace: project });
    await expect.element(screen.getByRole('tab', { name: 'main.rs (unsaved)' })).toBeVisible();
});

it('on a phone, gives every file a tab and closes none', async () => {
    const project = new Workspace(null, starter, memoryStorage());
    const screen = await render(EditorTabs, { workspace: project, everyFile: true });
    await expect.element(screen.getByRole('tab', { name: 'Cargo.toml' })).toBeVisible();
    await expect.element(screen.getByRole('button', { name: /^Close/ })).not.toBeInTheDocument();
});
