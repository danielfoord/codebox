import { expect, test, type Page } from '@playwright/test';

import { editorText, finishedStatus, openEditor, output, panel, shortcut } from './editor';

/** A colour token as the browser computes it, e.g. `rgb(252, 165, 165)`. */
async function token(page: Page, name: string): Promise<string> {
    return page.evaluate((property) => {
        const probe = document.body.appendChild(document.createElement('span'));
        probe.style.color = `var(${property})`;
        const colour = getComputedStyle(probe).color;
        probe.remove();
        return colour;
    }, name);
}

test('opens a new project', async ({ page }) => {
    await openEditor(page);
    await expect(page).toHaveTitle('Codebox');
    const tree = page.getByRole('tree', { name: 'Project files' });
    for (const name of ['main.rs', 'greeting.rs', 'Cargo.toml']) {
        await expect(tree.getByRole('treeitem', { name })).toBeVisible();
    }
    await expect(page.locator('aside').getByText('3 of 50 files')).toBeVisible();
    await expect(page.getByText('Rust stable · edition 2024')).toBeVisible();
    await expect(panel(page)).toContainText('Run your project to see its output here.');
});

test('runs the project', async ({ page }) => {
    await openEditor(page);
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    expect(await finishedStatus(page)).toMatch(/^Exited with code 0 in/);
    await expect(output(page)).toContainText('Hello, Codebox!');
});

test('reports build failures', async ({ page }) => {
    await openEditor(page, 'fn main() { let x: u32 = "no"; }');
    await page.getByRole('button', { name: 'Build', exact: true }).click();
    expect(await finishedStatus(page)).toMatch(/^Build failed in/);
    // Coloured as in the design: the headline and the ^^^ markers in the error colour, the location muted.
    const muted = await token(page, '--color-muted');
    const danger = await token(page, '--color-danger-text');
    await expect(output(page).getByText('error[E0308]: mismatched types')).toHaveCSS('color', danger);
    await expect(output(page).getByText('^^^^ expected `u32`')).toHaveCSS('color', danger);
    await expect(output(page).getByText('--> src/main.rs:1:26')).toHaveCSS('color', muted);
});

test('formats with rustfmt, as one undoable edit', async ({ page }) => {
    const messy = 'fn main(){let x=1;println!("{}",x);}';
    await openEditor(page, messy);
    await page.getByRole('button', { name: 'Format', exact: true }).click();
    expect(await finishedStatus(page)).toMatch(/^Formatted 1 file in/);
    await expect.poll(() => editorText(page)).toContain('    let x = 1;');

    await shortcut(page, 'z');
    await expect.poll(() => editorText(page)).toBe(messy);
});

test('creates, renames and deletes files', async ({ page }) => {
    await openEditor(page);
    const tree = page.getByRole('tree', { name: 'Project files' });

    await page.getByRole('button', { name: 'New file' }).click();
    await page.getByRole('textbox', { name: 'New file path' }).fill('src/util.rs');
    await page.keyboard.press('Enter');
    await expect(tree.getByRole('treeitem', { name: /util\.rs/ })).toBeVisible();
    await expect(page.getByRole('tab', { name: 'util.rs' })).toHaveAttribute('aria-selected', 'true');
    await expect(page.locator('aside').getByText('4 of 50 files')).toBeVisible();

    await tree.getByRole('treeitem', { name: /util\.rs/ }).hover();
    await page.getByRole('button', { name: 'Rename src/util.rs' }).click();
    await page.getByRole('textbox', { name: 'Rename src/util.rs' }).fill('src/helpers.rs');
    await page.keyboard.press('Enter');
    await expect(tree.getByRole('treeitem', { name: /helpers\.rs/ })).toBeVisible();

    await tree.getByRole('treeitem', { name: /helpers\.rs/ }).hover();
    await page.getByRole('button', { name: 'Delete src/helpers.rs' }).click();
    await page.getByRole('dialog', { name: 'Delete src/helpers.rs?' }).getByRole('button', { name: 'Delete' }).click();
    await expect(tree.getByRole('treeitem', { name: /helpers\.rs/ })).toHaveCount(0);
    await expect(page.locator('aside').getByText('3 of 50 files')).toBeVisible();
});

test('keeps unsaved edits across reloads until reset', async ({ page }) => {
    await openEditor(page);
    await shortcut(page, 'End');
    await page.keyboard.insertText('// draft note');
    await expect(page.getByRole('banner').getByText('Unsaved changes')).toBeVisible();
    // Drafts are written 300 ms after the last edit.
    await page.waitForTimeout(500);

    await page.reload();
    await expect(page.locator('.monaco-editor .view-lines')).toContainText('// draft note');
    await expect(page.getByRole('banner').getByText('Unsaved changes')).toBeVisible();

    await page.getByRole('button', { name: 'Reset' }).click();
    await page
        .getByRole('dialog', { name: 'Discard your changes?' })
        .getByRole('button', { name: 'Discard changes' })
        .click();
    await expect.poll(() => editorText(page)).not.toContain('// draft note');
    await expect(page.getByRole('banner').getByText('New project')).toBeVisible();
});

test('builds with nightly, which allows feature gates', async ({ page }) => {
    await openEditor(
        page,
        '#![feature(test)]\nextern crate test;\nfn main() { println!("{}", test::black_box(7)); }\n',
    );
    await page.getByRole('button', { name: 'Rust toolchain: stable' }).click();
    await page.getByRole('menuitemradio', { name: /^nightly/ }).click();
    await expect(page.getByText('Rust nightly · edition 2024')).toBeVisible();
    await page.getByRole('button', { name: 'Run', exact: true }).click();
    expect(await finishedStatus(page)).toMatch(/^Exited with code 0 in/);
    await expect(output(page)).toHaveText(/^7$/m);

    await page.reload();
    await expect(page.getByRole('button', { name: 'Rust toolchain: nightly' })).toBeVisible();
});

test('resizes the output panel by dragging', async ({ page }) => {
    await openEditor(page);
    const panel = page.locator('section[aria-label="Output"]');
    const before = (await panel.boundingBox())?.height ?? 0;
    const bar = await page.getByRole('separator', { name: 'Resize output panel' }).boundingBox();
    expect(bar?.width).toBeGreaterThan(100);
    if (!bar) return;

    await page.mouse.move(bar.x + bar.width / 2, bar.y + bar.height / 2);
    await page.mouse.down();
    await page.mouse.move(bar.x + bar.width / 2, bar.y - 150, { steps: 10 });
    await page.mouse.up();
    expect((await panel.boundingBox())?.height).toBeGreaterThan(before + 100);
});

test.describe('in dark mode', () => {
    test.use({ colorScheme: 'dark' });

    test('switches colour theme and remembers the choice', async ({ page }) => {
        await openEditor(page);
        const html = page.locator('html');
        await expect(html).toHaveClass(/\bdark\b/);

        const toggle = page.getByRole('button', { name: /^Colour theme/ });
        await expect(toggle).toHaveAccessibleName('Colour theme: System');
        await toggle.click();
        await expect(toggle).toHaveAccessibleName('Colour theme: Light');
        await expect(html).not.toHaveClass(/\bdark\b/);

        await page.reload();
        await expect(html).not.toHaveClass(/\bdark\b/);
        await expect(page.getByRole('button', { name: 'Colour theme: Light' })).toBeVisible();
    });
});

test('shows a not found page', async ({ page }) => {
    const response = await page.goto('/no-such-page');
    expect(response?.status()).toBe(404);
    await expect(page.getByRole('heading', { name: /This page doesn.t exist/ })).toBeVisible();
    await page.getByRole('link', { name: 'Start a new project' }).click();
    await expect(page.locator('.monaco-editor .view-lines')).toContainText('mod greeting;');
});

test('keeps the page working when the editor’s code won’t load, and loads it on Try again', async ({ page }) => {
    // The lazily loaded Monaco module: built, or served by Vite in development.
    const monaco = /\/(assets\/monaco-[\w-]+\.js|resources\/js\/lib\/monaco\.ts)(\?.*)?$/;
    await page.route(monaco, (route) => route.abort());
    await page.goto('/');
    await expect(page.getByRole('alert')).toContainText('The editor stopped working');
    await expect(page.getByRole('button', { name: 'Run', exact: true })).toBeEnabled();

    await page.unroute(monaco);
    await page.getByRole('button', { name: 'Try again' }).click();
    await expect(page.locator('.monaco-editor .view-lines')).toContainText('mod greeting;');
});
