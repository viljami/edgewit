import { defineCollection } from 'astro:content';
import { glob } from 'astro/loaders';
import { z } from 'astro/zod';
import { docsLoader } from '@astrojs/starlight/loaders';
import { docsSchema } from '@astrojs/starlight/schema';
import { blogSchema } from 'starlight-blog/schema';
import { tablesLoader } from './tables-loader';

export const collections = {
	docs: defineCollection({
		loader: docsLoader(),
		schema: docsSchema({ extend: (context) => blogSchema(context) }),
	}),
	// One file for each change on the releases page, so that parallel pull requests never edit the same lines.
	releases: defineCollection({
		loader: glob({ pattern: '*.md', base: './src/content/releases' }),
		schema: z.object({ version: z.string().regex(/^(vNEXT|\d+\.\d+\.\d+)$/) }).strict(),
	}),
	tables: defineCollection({ loader: tablesLoader('src/content/tables') }),
};
