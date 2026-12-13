import { expect, test, type Page } from '@playwright/test';

import { finishedStatus, openEditor, output, panel } from './editor';

const run = (page: Page) => page.getByRole('button', { name: 'Run', exact: true }).click();

test('explains an unavailable crate, without offering to try again', async ({ page }) => {
    await openEditor(
        page,
        'fn main() {}\n',
        '[package]\nname = "playground"\nversion = "0.1.0"\nedition = "2024"\n\n[dependencies]\nevil_crate = "1"\n',
    );
    await run(page);
    expect(await finishedStatus(page)).toBe('Not run');
    await expect(panel(page).getByRole('heading', { name: 'That crate isn’t available' })).toBeVisible();
    await expect(panel(page)).toContainText('unavailable crates: evil_crate.');
    await expect(panel(page)).toContainText('Available: ');
    await expect(panel(page).getByRole('button', { name: 'Try again' })).toHaveCount(0);
});

test('explains the time limit, and keeps the output', async ({ page }) => {
    await openEditor(page, 'fn main() {\n    println!("working");\n    loop {}\n}\n');
    await run(page);
    expect(await finishedStatus(page)).toMatch(/^Timed out running after/);
    await expect(panel(page).getByRole('heading', { name: 'Programs get 10 seconds' })).toBeVisible();
    await expect(output(page)).toContainText('working');
});

test('offers to try again when every sandbox is busy, and the retry runs', async ({ page }) => {
    await openEditor(page);
    // A full queue can't be produced on demand: the first request gets the server's 429 for it.
    let refused = false;
    await page.route('**/runs', async (route) => {
        if (refused || route.request().method() !== 'POST') return route.fallback();
        refused = true;
        await route.fulfill({ status: 429, json: { message: 'the run queue is full' } });
    });
    await run(page);
    expect(await finishedStatus(page)).toBe('Busy');
    await expect(panel(page).getByRole('heading', { name: 'Every sandbox is busy' })).toBeVisible();

    await panel(page).getByRole('button', { name: 'Try again' }).click();
    expect(await finishedStatus(page)).toMatch(/^Exited with code 0 in/);
    await expect(output(page)).toContainText('Hello, Codebox!');
});

test('reconnects to a dropped event stream and finishes the run', async ({ page }) => {
    await openEditor(
        page,
        'fn main() {\n    std::thread::sleep(std::time::Duration::from_secs(4));\n    println!("done");\n}\n',
    );
    let dropped = false;
    await page.route('**/runs/*/events', async (route) => {
        if (dropped) return route.fallback();
        dropped = true;
        await route.abort('connectionreset');
    });
    await run(page);
    await expect(page.getByRole('status')).toHaveText('Reconnecting…');
    await expect(panel(page).getByRole('heading', { name: 'Connection dropped mid-run' })).toBeVisible();

    expect(await finishedStatus(page)).toMatch(/^Exited with code 0 in/);
    await expect(output(page)).toContainText('· · · resumed');
    await expect(output(page)).toContainText('done');
});
