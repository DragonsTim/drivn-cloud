<script>
	import hljs from 'highlight.js/lib/common';
	import { ext } from '#lib/format.js';

	const MAX_BYTES = 2 * 1024 * 1024;
	let { url, item } = $props();
	let html = $state('');
	let truncated = $state(false);
	let error = $state(null);

	const PLAIN = new Set(['txt', 'log', 'csv', 'tsv', 'env', '']);

	$effect(() => {
		truncated = item.size > MAX_BYTES;
		fetch(url, { headers: truncated ? { range: `bytes=0-${MAX_BYTES - 1}` } : {} })
			.then((r) => (r.ok ? r.text() : Promise.reject(new Error(r.statusText))))
			.then((text) => {
				const e = ext(item.name);
				if (PLAIN.has(e)) {
					html = hljs.highlight(text, { language: 'plaintext' }).value;
				} else {
					const lang = hljs.getLanguage(e) ? e : null;
					html = lang ? hljs.highlight(text, { language: lang }).value : hljs.highlightAuto(text).value;
				}
			})
			.catch((e) => (error = e.message));
	});
</script>

<div class="wrap">
	{#if error}<p class="error">{error}</p>{/if}
	{#if truncated}<p class="muted">Showing the first 2 MB. Download the file to see all of it.</p>{/if}
	<pre class="hljs"><code>{@html html}</code></pre>
</div>

<style>
	.wrap {
		height: 100%;
		overflow: auto;
		padding: 16px;
	}
	pre {
		margin: 0 auto;
		max-width: 1100px;
		background: var(--bg);
		padding: 16px 20px;
		border-radius: var(--radius);
		font: 13px/1.5 ui-monospace, SFMono-Regular, Menlo, monospace;
		white-space: pre-wrap;
		word-break: break-word;
	}
	pre :global(.hljs-keyword),
	pre :global(.hljs-built_in),
	pre :global(.hljs-selector-tag) {
		color: #a626a4;
	}
	pre :global(.hljs-string),
	pre :global(.hljs-attr) {
		color: #50a14f;
	}
	pre :global(.hljs-number),
	pre :global(.hljs-literal) {
		color: #986801;
	}
	pre :global(.hljs-comment) {
		color: #a0a1a7;
		font-style: italic;
	}
	pre :global(.hljs-title),
	pre :global(.hljs-function) {
		color: #4078f2;
	}
	pre :global(.hljs-tag),
	pre :global(.hljs-name) {
		color: #e45649;
	}
</style>
