import { expect, it } from 'vite-plus/test';
import { userEvent } from 'vite-plus/test/browser';
import { render } from 'vitest-browser-svelte';

import ChannelPicker from './ChannelPicker.svelte';

it('switches the toolchain from its menu', async () => {
    const screen = await render(ChannelPicker, { channel: 'stable' });
    await screen.getByRole('button', { name: 'Rust toolchain: stable' }).click();
    await expect
        .element(screen.getByRole('menuitemradio', { name: /^stable/ }))
        .toHaveAttribute('aria-checked', 'true');

    await screen.getByRole('menuitemradio', { name: /^nightly/ }).click();
    await expect.element(screen.getByRole('button', { name: 'Rust toolchain: nightly' })).toBeVisible();
    await expect.element(screen.getByRole('menu')).not.toBeInTheDocument();
});

it('opens on the current channel, and works from the keyboard', async () => {
    const screen = await render(ChannelPicker, { channel: 'nightly' });
    await screen.getByRole('button', { name: 'Rust toolchain: nightly' }).click();
    await expect.element(screen.getByRole('menuitemradio', { name: /^nightly/ })).toHaveFocus();

    await userEvent.keyboard('{ArrowDown}{Enter}');
    await expect.element(screen.getByRole('button', { name: 'Rust toolchain: stable' })).toHaveFocus();
});

it('can’t be changed while a run is going', async () => {
    const screen = await render(ChannelPicker, { channel: 'stable', disabled: true });
    await expect.element(screen.getByRole('button', { name: 'Rust toolchain: stable' })).toBeDisabled();
});
