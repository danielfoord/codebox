import { afterEach, beforeEach, describe as group, expect, it, vi } from 'vite-plus/test';

import {
    Connection,
    RequestError,
    SESSION_ENDED_CLOSE_CODE,
    closeReason,
    isAnalyzed,
    method,
    projectPath,
    serverUri,
    socketUrl,
} from './analyzer';
import { AnalyzerSession, CAPACITY_RETRY_MS, SAVE_DELAY_MS, recovery, type SessionSocket } from './analyzer.svelte';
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

class FakeSocket implements SessionSocket {
    sent: Sent[] = [];
    closed: number | null = null;
    onopen: (() => void) | null = null;
    onmessage: ((event: { data: string }) => void) | null = null;
    onclose: ((event: { code: number; reason: string }) => void) | null = null;

    constructor(readonly url: string) {}

    send(data: string): void {
        this.sent.push(JSON.parse(data));
    }

    close(code?: number): void {
        this.closed = code ?? null;
    }

    deliver(message: object): void {
        this.onmessage?.({ data: JSON.stringify(message) });
    }

    methods(): string[] {
        return this.sent.map((message) => message.method);
    }

    end(reason: string): void {
        this.onclose?.({ code: SESSION_ENDED_CLOSE_CODE, reason });
    }
}

group('the wire', () => {
    it('reads catalogued close reasons and nothing else', () => {
        expect(closeReason(SESSION_ENDED_CLOSE_CODE, 'capacity')).toBe('capacity');
        expect(closeReason(SESSION_ENDED_CLOSE_CODE, 'made_up')).toBeNull();
        expect(closeReason(1006, 'crashed')).toBeNull();
    });

    it('maps project paths into the sandbox workspace and back', () => {
        expect(serverUri('src/main.rs')).toBe('file:///playground/src/main.rs');
        expect(projectPath('file:///playground/src/util.rs')).toBe('src/util.rs');
        expect(projectPath('file:///rustlib/src/rust/library/std/src/lib.rs')).toBeNull();
        expect(isAnalyzed('src/net/mod.rs')).toBe(true);
        expect(isAnalyzed('Cargo.toml')).toBe(false);
    });

    it('opens secure sockets from secure pages', () => {
        expect(socketUrl({ protocol: 'https:', host: 'codebox.dev' }, 'stable')).toBe(
            'wss://codebox.dev/analyzer/stable',
        );
        expect(socketUrl({ protocol: 'http:', host: 'localhost:8000' }, 'nightly')).toBe(
            'ws://localhost:8000/analyzer/nightly',
        );
    });
});

group('Connection', () => {
    it('matches responses to requests and dispatches notifications', async () => {
        const socket = new FakeSocket('');
        const connection = new Connection(socket);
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
        const socket = new FakeSocket('');
        const connection = new Connection(socket);
        const controller = new AbortController();
        const cancelled = connection.request('slow', {}, controller.signal);
        controller.abort();
        await expect(cancelled).rejects.toBeInstanceOf(RequestError);
        expect(socket.sent.at(-1)).toMatchObject({ method: method.cancelRequest, params: { id: 1 } });

        const pending = connection.request('never', {});
        connection.close();
        await expect(pending).rejects.toBeInstanceOf(RequestError);
    });
});

group('recovery', () => {
    it('follows the failure table', () => {
        expect(recovery(null, 0)).toBe('reconnect');
        expect(recovery('lost', 0)).toBe('reconnect');
        expect(recovery('idle', 0)).toBe('on-activity');
        expect(recovery('capacity', 0)).toBe('on-activity');
        expect(recovery('crashed', 1)).toBe('reconnect');
        expect(recovery('crashed', 2)).toBe('manual');
        expect(recovery('over_limit', 0)).toBe('manual');
    });
});

group('AnalyzerSession', () => {
    let files: ProjectFile[];
    let sockets: FakeSocket[];
    let session: AnalyzerSession;

    const socket = (): FakeSocket => sockets.at(-1)!;

    /** Opens the socket and answers the editor's `initialize`, as the runner does. */
    async function connect(): Promise<FakeSocket> {
        session.wake();
        const current = socket();
        current.onopen?.();
        const initialize = current.sent.find((message) => message.method === method.initialize)!;
        current.deliver({ jsonrpc: '2.0', id: initialize.id, result: { capabilities: {} } });
        // Lets the `initialize` response settle.
        await Promise.resolve();
        await Promise.resolve();
        return current;
    }

    beforeEach(() => {
        vi.useFakeTimers();
        vi.stubGlobal('location', { protocol: 'http:', host: 'localhost:8000' });
        files = [
            { path: 'src/main.rs', content: 'mod util;\nfn main() {}\n' },
            { path: 'src/util.rs', content: '' },
            { path: 'Cargo.toml', content: '[package]\n' },
        ];
        sockets = [];
        session = create(() => files);
    });

    function create(source: () => ProjectFile[]): AnalyzerSession {
        return new AnalyzerSession(source, 'stable', (url) => {
            const created = new FakeSocket(url);
            sockets.push(created);
            return created;
        });
    }

    afterEach(() => {
        vi.useRealTimers();
        vi.unstubAllGlobals();
    });

    it('waits for activity, then opens every Rust source', async () => {
        expect(sockets).toHaveLength(0);
        const current = await connect();
        expect(current.url).toBe('ws://localhost:8000/analyzer/stable');
        const opened = current.sent.filter((message) => message.method === method.didOpen);
        expect(opened.map((message) => message.params.textDocument?.uri)).toEqual([
            serverUri('src/main.rs'),
            serverUri('src/util.rs'),
        ]);
    });

    it('sends changes and deletions, then saves once typing pauses', async () => {
        const current = await connect();
        vi.advanceTimersByTime(SAVE_DELAY_MS);
        current.sent = [];

        files = [{ ...files[0], content: 'mod util;\nfn main() { 1 }\n' }, files[1]];
        session.sync();
        files = [files[0]];
        session.sync();
        expect(current.methods()).toEqual([method.didChange, method.didClose]);
        expect(current.sent[0].params.textDocument?.version).toBe(2);
        expect(current.sent[0].params.contentChanges).toEqual([{ text: 'mod util;\nfn main() { 1 }\n' }]);

        vi.advanceTimersByTime(SAVE_DELAY_MS - 1);
        expect(current.methods()).not.toContain(method.didSave);
        vi.advanceTimersByTime(1);
        expect(current.sent.at(-1)).toMatchObject({
            method: method.didSave,
            params: { textDocument: { uri: serverUri('src/main.rs') } },
        });
    });

    it('reads every file even before it can send, so the effect calling it tracks the files', () => {
        // The editor syncs from a Svelte effect, which re-runs only for what the first run read. Were sync() to
        // return before reading, the effect would never run again and no later edit would reach rust-analyzer.
        let reads = 0;
        const counted = (path: string): ProjectFile => ({
            path,
            get content() {
                reads++;
                return '';
            },
        });
        session = create(() => [counted('src/main.rs'), counted('src/util.rs')]);
        session.sync();
        expect(reads).toBe(2);
    });

    it('ignores diagnostics for text that has since changed', async () => {
        const current = await connect();
        const counts: number[] = [];
        session.ondiagnostics = (_path, diagnostics) => counts.push(diagnostics.length);
        files = [{ ...files[0], content: 'fn main() { 1 }\n' }, files[1]];
        session.sync();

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
        const current = await connect();
        expect(session.phase).toBe('indexing');
        current.deliver({ jsonrpc: '2.0', method: method.serverStatus, params: { health: 'ok', quiescent: true } });
        expect(session.phase).toBe('ready');
    });

    it('restarts after one crash and leaves a second to the person', async () => {
        (await connect()).end('crashed');
        expect(session.failure).toBe('crashed');
        vi.advanceTimersByTime(2000);
        expect(sockets).toHaveLength(2);

        (await connect()).end('crashed');
        vi.advanceTimersByTime(60_000);
        session.wake();
        expect(sockets).toHaveLength(2);
        expect(session.stuck).toBe(true);

        session.restart();
        expect(sockets).toHaveLength(3);
        expect(session.stuck).toBe(false);
    });

    it('asks a busy service again only after a while', async () => {
        (await connect()).end('capacity');
        session.wake();
        expect(sockets).toHaveLength(1);
        vi.advanceTimersByTime(CAPACITY_RETRY_MS);
        session.wake();
        expect(sockets).toHaveLength(2);
    });

    it('goes quiet when idle and comes back on the next activity', async () => {
        (await connect()).end('idle');
        expect(session.phase).toBe('off');
        expect(session.failure).toBeNull();
        session.wake();
        expect(sockets).toHaveLength(2);
    });

    it('replaces the session when the toolchain changes', async () => {
        const first = await connect();
        session.setChannel('nightly');
        expect(first.closed).toBe(1000);
        expect(socket().url).toBe('ws://localhost:8000/analyzer/nightly');
    });
});
