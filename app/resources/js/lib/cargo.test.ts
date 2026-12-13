import { expect, it } from 'vite-plus/test';

import { dependencyNames } from './cargo';

it('lists dependencies and dev-dependencies, in keys and tables, and nothing else', () => {
    const toml = [
        '[package]',
        'name = "playground"',
        'edition = "2024"',
        '',
        '[dependencies]',
        'rand = "0.9"',
        'serde = { version = "1", features = ["derive"] }',
        '"serde_json" = "1"',
        '',
        '[dependencies.tokio] # the runtime',
        'version = "1"',
        'features = ["full"]',
        '',
        '[dev-dependencies]',
        'itertools = "0.14"',
        '',
        '[profile.release]',
        'opt-level = 3',
    ].join('\n');
    expect(dependencyNames(toml)).toEqual(['itertools', 'rand', 'serde', 'serde_json', 'tokio']);
});

it('copes with no dependencies at all', () => {
    expect(dependencyNames('[package]\nname = "x"\n')).toEqual([]);
    expect(dependencyNames('')).toEqual([]);
});
