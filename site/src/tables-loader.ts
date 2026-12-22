import { readdir, readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import type { Loader } from 'astro/loaders';

/**
 * Loads each file of a folder as one Markdown table. A blank line separates the rows in the file, so that parallel
 * pull requests can change neighbouring rows without a merge conflict; Markdown itself wants the rows together.
 */
export function tablesLoader(base: string): Loader {
	return {
		name: 'tables',
		load: async ({ store, config, renderMarkdown, generateDigest, watcher }) => {
			const folder = new URL(`${base}/`, config.root);
			const loadAll = async () => {
				store.clear();
				for (const file of (await readdir(folder)).filter((name) => name.endsWith('.md'))) {
					const text = await readFile(new URL(file, folder), 'utf8');
					const table = text.split('\n').filter((line) => line.trim() !== '');
					const stray = table.find((line) => !/^\|.*\|$/.test(line));
					if (stray !== undefined) throw new Error(`${base}/${file}: not a table row: ${stray}`);
					const body = table.join('\n');
					store.set({ id: file.slice(0, -3), data: {}, body, digest: generateDigest(body), rendered: await renderMarkdown(body) });
				}
			};
			await loadAll();
			watcher?.add(fileURLToPath(folder));
			watcher?.on('change', (path) => path.startsWith(fileURLToPath(folder)) && loadAll());
		},
	};
}
