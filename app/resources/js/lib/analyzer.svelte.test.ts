import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe as group, expect, it, vi } from 'vite-plus/test';

import {
    Connection,
    RequestError,
    isAnalyzed,
    method,
    projectPath,
    serverUri,
    type FromWorker,
    type ToWorker,
} from './analyzer';
import { AnalyzerHost, DIAGNOSTICS_DELAY_MS, LoadError, type WasmAnalyzer } from './analyzer-host';
import { AnalyzerSession, DEPENDENCIES_SETTLE_MS, recovery, type AnalyzerWorker } from './analyzer.svelte';
import type { ProjectFile } from './workspace.svelte';

interface Sent {
    id?: number;
    method: string;
    params: {
        textDocument?: { uri: string; version?: number; text?: string };
        contentChanges?: { text: string }[];
        id?: number;
    };
}

class FakeWorker implements AnalyzerWorker {
    dependencies: string[] | null = null;
    sent: Sent[] = [];
    terminated = false;
    onmessage: ((event: { data: FromWorker }) => void) | null = null;
    onerror: (() => void) | null = null;

    postMessage(message: ToWorker): void {
        if (message.kind === 'start') this.dependencies = message.dependencies;
        else this.sent.push(JSON.parse(message.text));
    }

    terminate(): void {
        this.terminated = true;
    }

    deliver(message: object): void {
        this.onmessage?.({ data: { kind: 'message', text: JSON.stringify(message) } });
    }

    fail(failure: 'download' | 'crashed'): void {
        this.onmessage?.({ data: { kind: 'failed', failure } });
    }

    methods(): string[] {
        return this.sent.map((message) => message.method);
    }
}

group('the wire', () => {
    it('maps project paths to rust-analyzer’s and back', () => {
        expect(serverUri('src/main.rs')).toBe('file:///playground/src/main.rs');
        expect(projectPath('file:///playground/src/util.rs')).toBe('src/util.rs');
        expect(projectPath('file:///rustlib/library/std/src/lib.rs')).toBeNull();
        expect(isAnalyzed('src/net/mod.rs')).toBe(true);
        expect(isAnalyzed('Cargo.toml')).toBe(false);
    });
});

group('Connection', () => {
    it('matches responses to requests and dispatches notifications', async () => {
        const sent: string[] = [];
        const connection = new Connection({ send: (text) => sent.push(text) });
        const statuses: boolean[] = [];
        connection.on<{ quiescent: boolean }>(method.serverStatus, (status) => statuses.push(status.quiescent));

        const first = connection.request<string>('a', {});
        const second = connection.request<string>('b', {});
        connection.receive(JSON.stringify({ jsonrpc: '2.0', id: 2, result: 'two' }));
        connection.receive(
            JSON.stringify({ jsonrpc: '2.0', method: method.serverStatus, params: { quiescent: true } }),
        );
        connection.receive(JSON.stringify({ jsonrpc: '2.0', id: 1, result: 'one' }));

        expect(await first).toBe('one');
        expect(await second).toBe('two');
        expect(statuses).toEqual([true]);
    });

    it('cancels requests and rejects the rest when closed', async () => {
        const sent: Sent[] = [];
        const connection = new Connection({ send: (text) => sent.push(JSON.parse(text)) });
        const controller = new AbortController();
        const cancelled = connection.request('slow', {}, controller.signal);
        controller.abort();
        await expect(cancelled).rejects.toBeInstanceOf(RequestError);
        expect(sent.at(-1)).toMatchObject({ method: method.cancelRequest, params: { id: 1 } });

        const pending = connection.request('never', {});
        connection.close();
        await expect(pending).rejects.toBeInstanceOf(RequestError);
    });
});

group('recovery', () => {
    it('follows the failure table', () => {
        expect(recovery('download', 0)).toBe('retry');
        expect(recovery('crashed', 1)).toBe('retry');
        expect(recovery('crashed', 2)).toBe('manual');
        expect(recovery('unsupported', 0)).toBe('manual');
    });
});

group('AnalyzerHost', () => {
    class FakeAnalyzer implements WasmAnalyzer {
        handled: string[] = [];
        changed = false;
        diagnosed = 0;
        explode = false;

        handle(message: string): string[] {
            if (this.explode) throw new Error('unreachable');
            this.handled.push(message);
            this.changed = !message.includes('"id"');
            return message.includes('"id"') ? [`reply to ${message}`] : [];
        }

        pending(): boolean {
            return this.changed;
        }

        diagnostics(): string[] {
            this.changed = false;
            this.diagnosed++;
            return ['diagnostics'];
        }
    }

    let analyzer: FakeAnalyzer;
    let posted: FromWorker[];
    let finishLoading: () => void;
    let host: AnalyzerHost;

    beforeEach(() => {
        vi.useFakeTimers();
        analyzer = new FakeAnalyzer();
        posted = [];
        host = new AnalyzerHost(
            () => new Promise((resolve) => (finishLoading = () => resolve(analyzer))),
            (message) => posted.push(message),
        );
    });

    afterEach(() => vi.useRealTimers());

    const request = '{"id":1}';
    const change = '{"method":"textDocument/didChange"}';

    it('holds messages until rust-analyzer has loaded, then hands them over in order', async () => {
        host.receive({ kind: 'start', dependencies: [] });
        host.receive({ kind: 'message', text: change });
        host.receive({ kind: 'message', text: request });
        expect(analyzer.handled).toEqual([]);

        finishLoading();
        await vi.waitFor(() => expect(analyzer.handled).toEqual([change, request]));
        expect(posted).toEqual([{ kind: 'message', text: `reply to ${request}` }]);
    });

    it('runs diagnostics once changes settle', async () => {
        host.receive({ kind: 'start', dependencies: [] });
        finishLoading();
        await Promise.resolve();
        host.receive({ kind: 'message', text: change });
        vi.advanceTimersByTime(DIAGNOSTICS_DELAY_MS - 1);
        host.receive({ kind: 'message', text: change });
        vi.advanceTimersByTime(DIAGNOSTICS_DELAY_MS - 1);
        expect(analyzer.diagnosed).toBe(0);
        vi.advanceTimersByTime(1);
        expect(analyzer.diagnosed).toBe(1);
        expect(posted).toEqual([{ kind: 'message', text: 'diagnostics' }]);
    });

    it('reports a crash once and goes quiet', async () => {
        host.receive({ kind: 'start', dependencies: [] });
        finishLoading();
        await Promise.resolve();
        analyzer.explode = true;
        host.receive({ kind: 'message', text: request });
        host.receive({ kind: 'message', text: request });
        expect(posted).toEqual([{ kind: 'failed', failure: 'crashed' }]);
    });

    it('reports why loading failed', async () => {
        host = new AnalyzerHost(
            () => Promise.reject(new LoadError('download')),
            (message) => posted.push(message),
        );
        host.receive({ kind: 'start', dependencies: [] });
        await vi.waitFor(() => expect(posted).toEqual([{ kind: 'failed', failure: 'download' }]));
    });
});

group('AnalyzerSession', () => {
    // State, as the workspace's files are: the session follows them by itself.
    let files = $state<ProjectFile[]>([]);
    let workers: FakeWorker[];
    let session: AnalyzerSession;

    const worker = (): FakeWorker => workers.at(-1)!;

    /** Starts rust-analyzer and answers the editor's `initialize`, as the worker does once loaded. */
    async function start(): Promise<FakeWorker> {
        session.wake();
        const current = worker();
        const initialize = current.sent.find((message) => message.method === method.initialize)!;
        current.deliver({ jsonrpc: '2.0', id: initialize.id, result: { capabilities: {} } });
        // Lets the `initialize` response settle.
        await Promise.resolve();
        await Promise.resolve();
        return current;
    }

    function create(source: () => ProjectFile[], supported = true): AnalyzerSession {
        return new AnalyzerSession(
            source,
            () => {
                const created = new FakeWorker();
                workers.push(created);
                return created;
            },
            () => supported,
        );
    }

    beforeEach(() => {
        vi.useFakeTimers();
        files = [
            { path: 'src/main.rs', content: 'mod util;\nfn main() {}\n' },
            { path: 'src/util.rs', content: '' },
            { path: 'Cargo.toml', content: '[package]\nname = "playground"\n\n[dependencies]\nrand = "0.9"\n' },
        ];
        workers = [];
        session = create(() => files);
    });

    afterEach(() => {
        session.dispose();
        vi.useRealTimers();
    });

    it('waits for activity, then loads the crates Cargo.toml lists and opens every Rust source', async () => {
        expect(workers).toHaveLength(0);
        const current = await start();
        expect(current.dependencies).toEqual(['rand']);
        const opened = current.sent.filter((message) => message.method === method.didOpen);
        expect(opened.map((message) => message.params.textDocument?.uri)).toEqual([
            serverUri('src/main.rs'),
            serverUri('src/util.rs'),
        ]);
    });

    it('sends changes and deletions', async () => {
        const current = await start();
        current.sent = [];

        files = [{ ...files[0], content: 'mod util;\nfn main() { 1 }\n' }, files[1], files[2]];
        flushSync();
        files = [files[0], files[2]];
        flushSync();
        expect(current.methods()).toEqual([method.didChange, method.didClose]);
        expect(current.sent[0].params.textDocument?.version).toBe(2);
        expect(current.sent[0].params.contentChanges).toEqual([{ text: 'mod util;\nfn main() { 1 }\n' }]);
    });

    it('reloads with the new crates once Cargo.toml settles', async () => {
        const first = await start();
        const manifest = (dependencies: string) => ({ path: 'Cargo.toml', content: `[dependencies]\n${dependencies}` });
        files = [files[0], files[1], manifest('rand = "0.9"\nser')];
        flushSync();
        vi.advanceTimersByTime(DEPENDENCIES_SETTLE_MS / 2);
        files = [files[0], files[1], manifest('rand = "0.9"\nserde = "1"\n')];
        flushSync();
        vi.advanceTimersByTime(DEPENDENCIES_SETTLE_MS - 1);
        expect(workers).toHaveLength(1);
        vi.advanceTimersByTime(1);
        expect(first.terminated).toBe(true);
        expect(worker().dependencies).toEqual(['rand', 'serde']);
    });

    it('follows edits made before rust-analyzer starts, and after', async () => {
        files = [{ ...files[0], content: 'fn main() { 0 }\n' }, files[1], files[2]];
        flushSync();
        const current = await start();
        const opened = current.sent.find((message) => message.method === method.didOpen);
        expect(opened?.params.textDocument?.text).toBe('fn main() { 0 }\n');

        current.sent = [];
        files[0].content = 'fn main() { 1 }\n';
        flushSync();
        expect(current.methods()).toEqual([method.didChange]);
    });

    it('ignores diagnostics for text that has since changed', async () => {
        const current = await start();
        const counts: number[] = [];
        session.ondiagnostics = (_path, diagnostics) => counts.push(diagnostics.length);
        files = [{ ...files[0], content: 'fn main() { 1 }\n' }, files[1], files[2]];
        flushSync();

        const publish = (version: number, messages: string[]) =>
            current.deliver({
                jsonrpc: '2.0',
                method: method.publishDiagnostics,
                params: {
                    uri: serverUri('src/main.rs'),
                    version,
                    diagnostics: messages.map((message) => ({
                        range: { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } },
                        message,
                    })),
                },
            });
        publish(1, ['about the old text']);
        publish(2, []);
        expect(counts).toEqual([0]);
    });

    it('is ready once rust-analyzer has indexed', async () => {
        const current = await start();
        expect(session.phase).toBe('indexing');
        current.deliver({ jsonrpc: '2.0', method: method.serverStatus, params: { health: 'ok', quiescent: true } });
        expect(session.phase).toBe('ready');
    });

    it('restarts after one crash and leaves a second to the person', async () => {
        (await start()).fail('crashed');
        expect(session.failure).toBe('crashed');
        vi.advanceTimersByTime(2000);
        expect(workers).toHaveLength(2);

        worker().fail('crashed');
        vi.advanceTimersByTime(60_000);
        session.wake();
        expect(workers).toHaveLength(2);
        expect(session.stuck).toBe(true);

        session.restart();
        expect(workers).toHaveLength(3);
        expect(session.stuck).toBe(false);
    });

    it('retries a failed download with backoff', async () => {
        (await start()).fail('download');
        expect(session.failure).toBe('download');
        session.wake();
        expect(workers).toHaveLength(1);
        vi.advanceTimersByTime(2000);
        expect(workers).toHaveLength(2);
        worker().fail('download');
        vi.advanceTimersByTime(2000);
        expect(workers).toHaveLength(2);
        vi.advanceTimersByTime(2000);
        expect(workers).toHaveLength(3);
    });

    it('says so when the browser can’t run it, and doesn’t try', () => {
        session = create(() => files, false);
        session.wake();
        expect(workers).toHaveLength(0);
        expect(session.failure).toBe('unsupported');
        expect(session.stuck).toBe(true);
    });

    it('fails, rather than loading forever, when the browser refuses the worker', () => {
        let attempts = 0;
        session = new AnalyzerSession(
            () => files,
            () => {
                attempts++;
                throw new DOMException('cannot be accessed from origin', 'SecurityError');
            },
            () => true,
        );
        session.wake();
        expect(session.phase).toBe('ended');
        expect(session.failure).toBe('crashed');
        vi.advanceTimersByTime(2000);
        expect(attempts).toBe(2);
        expect(session.stuck).toBe(true);
    });

    it('stops the worker when the editor goes away', async () => {
        const current = await start();
        session.stop();
        expect(current.terminated).toBe(true);
        expect(session.phase).toBe('off');
    });
});
