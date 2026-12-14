import { expect, test } from '@playwright/test';

import { openEditor } from './editor';

const SNAPSHOT_URL = /\/p\/[A-Za-z0-9]{10}$/;

test('shares the project at a link that opens it again', async ({ page, context }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    // Unique per run: identical content would share to an earlier run's link.
    const main = `fn main() { println!("shared {}"); }\n`.replace('{}', String(Date.now()));
    await openEditor(page, main);
    await expect(page.getByText('Unsaved changes')).toBeVisible();

    await page.getByRole('button', { name: 'Share' }).click();
    await expect(page).toHaveURL(SNAPSHOT_URL);
    await expect(page.getByRole('status').filter({ hasText: 'Link copied' })).toBeVisible();
    const link = page.url();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(link);
    const id = link.split('/').pop();
    await expect(page.getByText(`Snapshot ${id}`, { exact: true })).toBeVisible();

    // Sharing again without changes gives the same link.
    await page.getByRole('button', { name: 'Share' }).click();
    await expect(page.getByRole('status').filter({ hasText: 'Link copied' })).toBeVisible();
    await expect(page).toHaveURL(link);

    // Someone else opening the link sees the same files.
    const other = await context.newPage();
    await other.goto(link);
    await expect(other.locator('.monaco-editor .view-lines')).toContainText('shared');
    await expect(other.getByText(`Snapshot ${id}`, { exact: true })).toBeVisible();
    const tree = other.getByRole('tree', { name: 'Project files' });
    await expect(tree.getByRole('treeitem', { name: 'Cargo.toml' })).toBeVisible();
    await expect(tree.getByRole('treeitem', { name: 'greeting.rs' })).toHaveCount(0);
});

test('shows why a project was not shared, keeping the edits', async ({ page }) => {
    await openEditor(page, 'fn main() {}\n', '[package]\nname = "playground"\n\n[dependencies]\nnot-a-crate = "1"\n');
    await page.getByRole('button', { name: 'Share' }).click();
    const refusal = page.getByRole('alert').filter({ hasText: 'unavailable crates: not-a-crate' });
    await expect(refusal).toBeVisible();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.getByText('Unsaved changes')).toBeVisible();
    await page.getByRole('button', { name: 'Dismiss' }).click();
    await expect(refusal).toBeHidden();
});
