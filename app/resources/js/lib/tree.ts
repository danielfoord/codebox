export interface TreeNode {
    name: string;
    path: string;
    children?: TreeNode[];
}

/** Groups flat file paths into a directory tree: directories first, then files, each sorted by name. */
export function buildTree(paths: string[]): TreeNode[] {
    const root: TreeNode[] = [];
    for (const path of paths) {
        const parts = path.split('/');
        let level = root;
        parts.forEach((name, index) => {
            const nodePath = parts.slice(0, index + 1).join('/');
            if (index === parts.length - 1) {
                level.push({ name, path: nodePath });
                return;
            }
            let dir = level.find((node) => node.children && node.name === name);
            if (!dir) {
                dir = { name, path: nodePath, children: [] };
                level.push(dir);
            }
            level = dir.children!;
        });
    }
    return sortTree(root);
}

function sortTree(nodes: TreeNode[]): TreeNode[] {
    return nodes
        .map((node) => (node.children ? { ...node, children: sortTree(node.children) } : node))
        .sort((a, b) => Number(!!b.children) - Number(!!a.children) || a.name.localeCompare(b.name));
}
