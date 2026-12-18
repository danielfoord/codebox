import { expect, it, vi } from 'vite-plus/test';
import { render } from 'vitest-browser-svelte';

import OutputPanel from './OutputPanel.svelte';
import { idle, type RunState } from '../lib/run.svelte';

const handlers = () => ({ onclear: vi.fn(), onretry: vi.fn() });

it('says how to run before the first run', async () => {
    const screen = await render(OutputPanel, { run: idle, ...handlers() });
    await expect.element(screen.getByText('Run your project to see its output here.', { exact: false })).toBeVisible();
});

it('shows a finished run’s output and status, and clears it', async () => {
    const run: RunState = {
        ...idle,
        phase: 'finished',
        mode: 'run',
        chunks: [{ stream: 'stdout', data: 'Hello, Codebox!\n' }],
        exit: {
            type: 'exited',
            stage: 'running',
            code: 0,
            duration_ms: 500,
            timed_out: false,
            cancelled: false,
            out_of_memory: false,
            truncated: false,
        },
    };
    const props = handlers();
    const screen = await render(OutputPanel, { run, ...props });
    await expect.element(screen.getByRole('status')).toHaveTextContent('Exited with code 0 in 0.5s');
    await expect.element(screen.getByText('Hello, Codebox!')).toBeVisible();

    await screen.getByRole('button', { name: 'Clear' }).click();
    expect(props.onclear).toHaveBeenCalledOnce();
});

it('explains a failure that wasn’t the code’s, and offers to try again', async () => {
    const run: RunState = { ...idle, phase: 'finished', mode: 'run', failure: { reason: 'queue_full' } };
    const props = handlers();
    const screen = await render(OutputPanel, { run, ...props });
    await expect.element(screen.getByRole('heading', { name: 'Every sandbox is busy' })).toBeVisible();

    await screen.getByRole('button', { name: 'Try again' }).click();
    expect(props.onretry).toHaveBeenCalledOnce();
});
