import { expect, test } from '@playwright/test';

import { finishedStatus, openEditor, output } from './editor';

test.beforeEach(async ({ page }) => openEditor(page));

test('switches between code and output', async ({ page }) => {
    const views = page.getByRole('navigation', { name: 'View' });
    for (const name of ['main.rs', 'greeting.rs', 'Cargo.toml']) {
        await expect(page.getByRole('tab', { name })).toBeVisible();
    }
    await expect(page.getByRole('tree', { name: 'Project files' })).toBeHidden();

    await page.getByRole('button', { name: 'Run', exact: true }).click();
    await expect(views.getByRole('button', { name: 'Output' })).toHaveAttribute('aria-pressed', 'true');
    expect(await finishedStatus(page)).toMatch(/^Exited with code 0 in/);
    await expect(output(page)).toContainText('Hello, Codebox!');

    await views.getByRole('button', { name: 'Code' }).click();
    await expect(page.locator('.monaco-editor .view-lines')).toBeVisible();
});

test('opens the files sheet from the menu', async ({ page }) => {
    await page.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Files' }).click();
    const tree = page.getByRole('tree', { name: 'Project files' });
    await expect(tree.getByRole('treeitem', { name: /greeting\.rs/ })).toBeVisible();
    await page.getByRole('button', { name: 'Done' }).click();
    await expect(tree).toBeHidden();
});

test('shares from the menu', async ({ page }) => {
    await page.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Share' }).click();
    await expect(page).toHaveURL(/\/p\/[A-Za-z0-9]{10}$/);
    await expect(page.getByRole('status').filter({ hasText: /Link copied|link is in the address bar/ })).toBeVisible();
});
