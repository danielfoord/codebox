/// <reference lib="webworker" />
/**
 * rust-analyzer's Web Worker. It downloads crates/analyzer's wasm module and the source packs the project
 * needs (`task analyzer:build` writes them to public/analyzer/, each named by its content so the browser
 * caches it for good) and runs it through `AnalyzerHost`.
 */
import type { ToWorker } from './analyzer';
import { AnalyzerHost, LoadError, type Loader, type WasmAnalyzer } from './analyzer-host';

/** Where the build puts it, under public/. A worker always shares its page's origin. */
const BASE_PATH = '/analyzer/';

/** public/analyzer/manifest.json: the current files' names. */
interface Manifest {
    graph: string;
    module: string;
    wasm: string;
}

/** The wasm-bindgen module (`--target web`) for crates/analyzer. */
interface AnalyzerModule {
    default(options: { module_or_path: string }): Promise<object>;
    Analyzer: new (graph: string, dependencies: string[]) => LoadingAnalyzer;
}

interface LoadingAnalyzer extends WasmAnalyzer {
    /** The pack files the project needs. */
    packs(): string[];
    add_pack(position: number, text: string): void;
    /** Builds rust-analyzer's database, once every pack is in. */
    start(): void;
}

declare const self: DedicatedWorkerGlobalScope;

function loader(base: string): Loader {
    const download = async (name: string, init?: RequestInit): Promise<string> => {
        const response = await fetch(base + name, init).catch(() => null);
        if (!response?.ok) throw new LoadError('download');
        return response.text();
    };
    return async (dependencies) => {
        if (typeof WebAssembly === 'undefined') throw new LoadError('unsupported');
        // Revalidated every time: it names the rest, which change with each build.
        const manifest: Manifest = JSON.parse(await download('manifest.json', { cache: 'no-cache' }));
        const module: AnalyzerModule = await import(/* @vite-ignore */ base + manifest.module).catch(() => {
            throw new LoadError('download');
        });
        await module.default({ module_or_path: base + manifest.wasm }).catch(() => {
            throw new LoadError('download');
        });
        const analyzer = new module.Analyzer(await download(manifest.graph), dependencies);
        const packs = await Promise.all(analyzer.packs().map((pack) => download(pack)));
        packs.forEach((text, position) => analyzer.add_pack(position, text));
        analyzer.start();
        return analyzer;
    };
}

const host = new AnalyzerHost(loader(new URL(BASE_PATH, self.location.origin).href), (message) =>
    self.postMessage(message),
);
self.onmessage = (event: MessageEvent<ToWorker>) => host.receive(event.data);
