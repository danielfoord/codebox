/**
 * Starts a module worker from `script`, wherever it's served. In development Vite serves scripts from its own
 * origin, and a browser won't start a worker from another origin; a module worker made from a blob of this page's
 * origin may import one, though, and its `location` stays this page's (where it finds public/analyzer/, say).
 */
export function moduleWorker(script: URL): Worker {
    if (script.origin === location.origin) return new Worker(script, { type: 'module' });
    const shim = new Blob([`import ${JSON.stringify(script.href)};`], { type: 'text/javascript' });
    return new Worker(URL.createObjectURL(shim), { type: 'module' });
}
