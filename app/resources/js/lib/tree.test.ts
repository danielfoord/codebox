import { expect, it } from 'vite-plus/test';

import { buildTree } from './tree';

it('nests paths into directories, directories first', () => {
    expect(buildTree(['src/main.rs', 'Cargo.toml', 'src/net/http.rs', 'src/app.rs'])).toEqual([
        {
            name: 'src',
            path: 'src',
            children: [
                { name: 'net', path: 'src/net', children: [{ name: 'http.rs', path: 'src/net/http.rs' }] },
                { name: 'app.rs', path: 'src/app.rs' },
                { name: 'main.rs', path: 'src/main.rs' },
            ],
        },
        { name: 'Cargo.toml', path: 'Cargo.toml' },
    ]);
});
