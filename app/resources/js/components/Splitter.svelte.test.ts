import { expect, it } from 'vite-plus/test';
import { userEvent } from 'vite-plus/test/browser';
import { render } from 'vitest-browser-svelte';

import Splitter from './Splitter.svelte';

const props = { size: 240, orientation: 'vertical', min: 160, max: 480, label: 'Resize explorer' } as const;

it('resizes from the keyboard, within its bounds', async () => {
    const screen = await render(Splitter, props);
    const separator = screen.getByRole('separator', { name: 'Resize explorer' });
    (separator.element() as HTMLElement).focus();

    await userEvent.keyboard('{ArrowRight}');
    await expect.element(separator).toHaveAttribute('aria-valuenow', '256');
    await userEvent.keyboard('{ArrowLeft}'.repeat(10));
    await expect.element(separator).toHaveAttribute('aria-valuenow', '160');
});

it('grows the other way for a panel at the bottom', async () => {
    const screen = await render(Splitter, { ...props, orientation: 'horizontal', invert: true });
    const separator = screen.getByRole('separator');
    (separator.element() as HTMLElement).focus();

    await userEvent.keyboard('{ArrowUp}');
    await expect.element(separator).toHaveAttribute('aria-valuenow', '256');
});
