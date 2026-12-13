import { expect, it, vi } from 'vite-plus/test';
import { render } from 'vitest-browser-svelte';

import ConfirmDialog from './ConfirmDialog.svelte';

async function open(onconfirm = vi.fn()) {
    const screen = await render(ConfirmDialog, {
        title: 'Delete src/util.rs?',
        message: 'The file and everything in it are removed from the project.',
        action: 'Delete',
        onconfirm,
    });
    screen.component.show();
    return { screen, onconfirm };
}

it('asks in a modal dialog, and does nothing on Cancel', async () => {
    const { screen, onconfirm } = await open();
    const dialog = screen.getByRole('dialog', { name: 'Delete src/util.rs?' });
    await expect.element(dialog).toBeVisible();
    await screen.getByRole('button', { name: 'Cancel' }).click();
    await expect.element(dialog).not.toBeInTheDocument();
    expect(onconfirm).not.toHaveBeenCalled();
});

it('confirms once, and closes', async () => {
    const { screen, onconfirm } = await open();
    await screen.getByRole('button', { name: 'Delete' }).click();
    expect(onconfirm).toHaveBeenCalledOnce();
    await expect.element(screen.getByRole('dialog')).not.toBeInTheDocument();
});
