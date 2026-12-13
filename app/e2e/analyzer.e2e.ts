import { expect, test, type Page } from '@playwright/test';

import { openEditor } from './editor';

/** A cold analyzer indexes the allowlisted crates first; a warm one from the runner's pool is ready at once. */
const READY_TIMEOUT = 150_000;

test.describe.configure({ timeout: 240_000 });

const MAIN = 'fn double(x: i32) -> i32 {\n    x * 2\n}\n\nfn main() {\n    let text: String = double(2);\n}\n';

/** Focuses the editor, which starts the session, and waits until rust-analyzer has indexed the project. */
async function analyzerReady(page: Page): Promise<void> {
    await page.locator('.monaco-editor .view-lines').click();
    await expect(page.getByText('rust-analyzer ready')).toBeVisible({ timeout: READY_TIMEOUT });
}

test('completes, hovers and flags type errors from rust-analyzer', async ({ page }) => {
    await openEditor(page, MAIN);
    await analyzerReady(page);

    // `cargo check` (clippy) runs once typing pauses and finds the mismatch rust-analyzer alone doesn't.
    await expect(page.locator('.monaco-editor .squiggly-error').first()).toBeVisible({ timeout: 90_000 });

    await page.locator('.monaco-editor .view-lines').getByText('double', { exact: true }).last().hover();
    // Monaco keeps a hidden glyph-margin hover alongside the content one.
    await expect(page.locator('.monaco-hover:not(.hidden)')).toContainText('fn double(x: i32) -> i32');

    // Type at the end of `main` and let the `::` trigger completion.
    await page.locator('.monaco-editor .view-lines').getByText('let text').click();
    await page.keyboard.press('End');
    await page.keyboard.press('Enter');
    await page.keyboard.type('std::coll');
    await expect(page.locator('.monaco-editor .suggest-widget')).toContainText('collections', { timeout: 30_000 });
});

test('keeps up with every edit, not only the ones that ask for completions', async ({ page }) => {
    await openEditor(page, 'fn main() {\n    let x = 1;\n    println!("{x}");\n}\n');
    await analyzerReady(page);
    await expect(page.locator('.monaco-editor .squiggly-error')).toHaveCount(0);

    await page.locator('.monaco-editor .view-lines').getByText('let x').click();
    await page.keyboard.press('End');
    await page.keyboard.press('Enter');
    await page.keyboard.type('let y = ;');
    await expect(page.locator('.monaco-editor .squiggly-error').first()).toBeVisible({ timeout: 30_000 });

    // A digit asks rust-analyzer nothing, so only the edit itself can clear the error.
    await page.keyboard.press('ArrowLeft');
    await page.keyboard.type('2');
    await expect(page.locator('.monaco-editor .squiggly-error')).toHaveCount(0, { timeout: 30_000 });
});
