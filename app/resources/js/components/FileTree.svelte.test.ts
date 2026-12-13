import { expect, it } from 'vite-plus/test';
import { userEvent } from 'vite-plus/test/browser';
import { render } from 'vitest-browser-svelte';

import FileTree from './FileTree.svelte';
import { memoryStorage, starter } from '../testing/fixtures';
import { Workspace } from '../lib/workspace.svelte';

const workspace = (): Workspace => new Workspace(null, starter, memoryStorage());

it('adds a file and opens it', async () => {
    const project = workspace();
    const screen = await render(FileTree, { workspace: project });
    await screen.getByRole('button', { name: 'New file' }).click();
    await screen.getByRole('textbox', { name: 'New file path' }).fill('src/util.rs');
    await userEvent.keyboard('{Enter}');

    await expect.element(screen.getByRole('treeitem', { name: /util\.rs/ })).toBeVisible();
    expect(project.active).toBe('src/util.rs');
    await expect.element(screen.getByText('3 of 50 files', { exact: false })).toBeVisible();
});

it('says why a name won’t do, and Escape gives up', async () => {
    const screen = await render(FileTree, { workspace: workspace() });
    await screen.getByRole('button', { name: 'New file' }).click();
    await screen.getByRole('textbox', { name: 'New file path' }).fill('src/my-util.rs');
    await userEvent.keyboard('{Enter}');
    await expect.element(screen.getByRole('alert')).toHaveTextContent('Use Rust module names: letters, digits and _');

    await userEvent.keyboard('{Escape}');
    await expect.element(screen.getByRole('textbox')).not.toBeInTheDocument();
    await expect.element(screen.getByRole('alert')).not.toBeInTheDocument();
});

it('renames a module', async () => {
    const project = workspace();
    project.create('src/util.rs');
    const screen = await render(FileTree, { workspace: project });
    await screen.getByRole('treeitem', { name: /util\.rs/ }).hover();
    await screen.getByRole('button', { name: 'Rename src/util.rs' }).click();
    await screen.getByRole('textbox', { name: 'Rename src/util.rs' }).fill('src/helpers.rs');
    await userEvent.keyboard('{Enter}');

    expect(project.paths).toEqual(['src/main.rs', 'Cargo.toml', 'src/helpers.rs']);
});

it('deletes only once confirmed, and never a file every project needs', async () => {
    const project = workspace();
    project.create('src/util.rs');
    const screen = await render(FileTree, { workspace: project });
    await expect.element(screen.getByRole('button', { name: 'Delete src/main.rs' })).not.toBeInTheDocument();

    await screen.getByRole('treeitem', { name: /util\.rs/ }).hover();
    await screen.getByRole('button', { name: 'Delete src/util.rs' }).click();
    expect(project.has('src/util.rs')).toBe(true);
    await screen.getByRole('dialog').getByRole('button', { name: 'Delete' }).click();
    expect(project.has('src/util.rs')).toBe(false);
});
