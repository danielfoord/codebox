import { defineConfig, devices } from '@playwright/test';

const ci = Boolean(process.env.CI);

/**
 * End-to-end tests against the whole stack: this app, Postgres, NATS, the runner and the sandbox image.
 * `task e2e` starts what's missing; locally they reuse a running `task dev`. Branded Chrome (`channel: 'chrome'`)
 * is already installed on GitHub's Ubuntu runners, so there's no browser download.
 */
export default defineConfig({
    testDir: 'e2e',
    testMatch: '**/*.e2e.ts',
    fullyParallel: true,
    forbidOnly: ci,
    retries: ci ? 1 : 0,
    // Runs share the runner's job slots; more workers would mostly queue.
    workers: 2,
    timeout: 90_000,
    reporter: ci ? [['github'], ['html', { open: 'never' }]] : 'list',
    use: {
        baseURL: 'http://localhost:8000',
        channel: 'chrome',
        trace: 'retain-on-failure',
    },
    projects: [
        {
            name: 'desktop',
            testIgnore: '**/phone.e2e.ts',
            use: { ...devices['Desktop Chrome'], channel: 'chrome', viewport: { width: 1440, height: 900 } },
        },
        {
            name: 'phone',
            testMatch: '**/phone.e2e.ts',
            use: { channel: 'chrome', viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true },
        },
    ],
    webServer: {
        command: 'cargo run --quiet',
        url: 'http://localhost:8000/up',
        // The first `cargo run` may compile the app.
        timeout: 600_000,
        reuseExistingServer: !ci,
        stdout: 'ignore',
        stderr: 'pipe',
    },
});
