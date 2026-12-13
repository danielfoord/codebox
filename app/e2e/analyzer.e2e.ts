import { expect, test, type Page } from '@playwright/test';

import { openEditor } from './editor';

/** rust-analyzer downloads, then indexes the standard library in the page's worker: seconds, slower on CI. */
const READY_TIMEOUT = 90_000;

test.describe.configure({ timeout: 150_000 });

const MAIN = 'fn double(x: i32) -> i32 {\n    x * 2\n}\n\nfn main() {\n    let text: String = double(2);\n}\n';

/** Focuses the editor, which starts rust-analyzer, and waits until it has indexed the project. */
async function analyzerReady(page: Page): Promise<void> {
    await page.locator('.monaco-editor .view-lines').click();
    await expect(page.getByText('rust-analyzer ready')).toBeVisible({ timeout: READY_TIMEOUT });
}

test('completes, hovers and flags type errors from rust-analyzer', async ({ page }) => {
    await openEditor(page, MAIN);
    await analyzerReady(page);

    await expect(page.locator('.monaco-editor .squiggly-error').first()).toBeVisible({ timeout: 30_000 });

    await page.locator('.monaco-editor .view-lines').getByText('double', { exact: true }).last().hover();
    // Monaco keeps a hidden glyph-margin hover alongside the content one.
    await expect(page.locator('.monaco-hover:not(.hidden)')).toContainText('fn double(x: i32) -> i32');

    // Type at the end of `main` and let the `::` trigger completion.
    await page.locator('.monaco-editor .view-lines').getByText('let text').click();
    await page.keyboard.press('End');
    await page.keyboard.press('Enter');
    await page.keyboard.type('std::coll');
    await expect(page.locator('.monaco-editor .suggest-widget')).toContainText('collections', { timeout: 30_000 });

    // Methods, whose items carry documentation and edits: `.` triggers, typing filters.
    await page.keyboard.press('Escape');
    await page.keyboard.press('Enter');
    await page.keyboard.type('vec![1].iter().ma');
    await expect(page.locator('.monaco-editor .suggest-widget')).toContainText('map', { timeout: 30_000 });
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

test('knows the crates Cargo.toml lists', async ({ page }) => {
    const cargo =
        '[package]\nname = "playground"\nversion = "0.1.0"\nedition = "2024"\n\n[dependencies]\nserde_json = "1"\n';
    await openEditor(page, 'fn main() {\n    let value: u8 = serde_json::json!({});\n}\n', cargo);
    await analyzerReady(page);
    // `json!` builds a `serde_json::Value`, which rust-analyzer can only know from the crate's source.
    await expect(page.locator('.monaco-editor .squiggly-error').first()).toBeVisible({ timeout: 30_000 });
    // The squiggle is drawn under the text, which takes the pointer; Monaco shows the marker's hover either way.
    await page.locator('.monaco-editor .squiggly-error').first().hover({ force: true });
    await expect(page.locator('.monaco-hover:not(.hidden)')).toContainText('Value');
});
