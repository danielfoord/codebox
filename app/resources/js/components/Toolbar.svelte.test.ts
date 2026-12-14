import { afterEach, expect, it, vi } from 'vite-plus/test';
import { page } from 'vite-plus/test/browser';
import { render } from 'vitest-browser-svelte';

import Toolbar from './Toolbar.svelte';
import EditorFixture from '../testing/EditorFixture.svelte';
import { memoryStorage, starter } from '../testing/fixtures';
import { EditorSession } from '../lib/editor.svelte';

const DESKTOP = { width: 1280, height: 800 };
const PHONE = { width: 390, height: 844 };

let session: EditorSession;

async function toolbar(viewport: { width: number; height: number }) {
    await page.viewport(viewport.width, viewport.height);
    session = new EditorSession(() => ({ id: null, channel: null, files: starter }), memoryStorage());
    const props = { onreset: vi.fn(), onfiles: vi.fn() };
    const screen = await render(Toolbar, props, { wrapper: EditorFixture, wrapperProps: { session } });
    return { screen, ...props };
}

afterEach(() => session.dispose());

it('offers Reset once there are changes', async () => {
    const { screen, onreset } = await toolbar(DESKTOP);
    await expect.element(screen.getByRole('button', { name: 'Reset' })).not.toBeInTheDocument();
    await expect.element(screen.getByText('New project')).toBeVisible();

    session.workspace.update('src/main.rs', 'fn main() { 1 }\n');
    await screen.getByRole('button', { name: 'Reset' }).click();
    expect(onreset).toHaveBeenCalledOnce();
    await expect.element(screen.getByText('Unsaved changes')).toBeVisible();
});

it('remembers the toolchain', async () => {
    const { screen } = await toolbar(DESKTOP);
    await screen.getByRole('button', { name: 'Rust toolchain: stable' }).click();
    await screen.getByRole('menuitemradio', { name: /^nightly/ }).click();
    expect(session.channel).toBe('nightly');
});

it('shares the project', async () => {
    const { screen } = await toolbar(DESKTOP);
    const share = vi.spyOn(session, 'share').mockImplementation(() => {});
    await screen.getByRole('button', { name: 'Share' }).click();
    expect(share).toHaveBeenCalledOnce();

    session.sharing = true;
    await expect.element(screen.getByRole('button', { name: 'Sharing…' })).toBeDisabled();
});

it('puts the rest behind More actions on a phone', async () => {
    const { screen, onfiles } = await toolbar(PHONE);
    await expect.element(screen.getByRole('button', { name: 'Build' })).not.toBeInTheDocument();

    await screen.getByRole('button', { name: 'More actions' }).click();
    await expect.element(screen.getByRole('menuitem', { name: 'Discard changes' })).not.toBeInTheDocument();
    await screen.getByRole('menuitem', { name: 'Files' }).click();
    expect(onfiles).toHaveBeenCalledOnce();

    const share = vi.spyOn(session, 'share').mockImplementation(() => {});
    await screen.getByRole('button', { name: 'More actions' }).click();
    await screen.getByRole('menuitem', { name: 'Share' }).click();
    expect(share).toHaveBeenCalledOnce();
});
