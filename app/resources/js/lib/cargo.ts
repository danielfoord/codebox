/**
 * The crates a `Cargo.toml` depends on, by name: `[dependencies]` and `[dev-dependencies]` (tests are analysed
 * too), as keys or `[dependencies.name]` tables. Enough TOML for rust-analyzer to know which crates to load;
 * the runner validates the file for real.
 */
export function dependencyNames(toml: string): string[] {
    const names = new Set<string>();
    let inDependencies = false;
    for (const line of toml.split('\n')) {
        const header = line.match(TABLE_HEADER);
        if (header) {
            const table = header[1].trim();
            inDependencies = DEPENDENCY_TABLES.has(table);
            const named = table.match(DEPENDENCY_TABLE);
            if (named) names.add(unquote(named[1]));
            continue;
        }
        const entry = inDependencies && line.match(KEY);
        if (entry) names.add(unquote(entry[1]));
    }
    return [...names].sort();
}

const TABLE_HEADER = /^\s*\[([^\]]+)\]\s*(?:#.*)?$/;
const DEPENDENCY_TABLES = new Set(['dependencies', 'dev-dependencies']);
const DEPENDENCY_TABLE = /^(?:dev-)?dependencies\.\s*("[^"]+"|[\w-]+)\s*$/;
const KEY = /^\s*("[^"]+"|[\w-]+)\s*=/;

function unquote(key: string): string {
    return key.replace(/^"|"$/g, '');
}
