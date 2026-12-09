<script>
	import { marked } from 'marked';
	import DOMPurify from 'dompurify';

	let { url } = $props();
	let html = $state('');
	let error = $state(null);

	$effect(() => {
		fetch(url)
			.then((r) => (r.ok ? r.text() : Promise.reject(new Error(r.statusText))))
			.then(async (text) => (html = DOMPurify.sanitize(await marked.parse(text))))
			.catch((e) => (error = e.message));
	});
</script>

<div class="wrap">
	{#if error}<p class="error">{error}</p>{/if}
	<article class="md">{@html html}</article>
</div>

<style>
	.wrap {
		height: 100%;
		overflow: auto;
		padding: 16px;
	}
	.md {
		max-width: 820px;
		margin: 0 auto;
		background: var(--bg);
		padding: 32px 48px;
		border-radius: var(--radius);
		line-height: 1.6;
	}
	.md :global(pre) {
		background: var(--bg-alt);
		padding: 12px;
		border-radius: 8px;
		overflow: auto;
	}
	.md :global(code) {
		font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
		font-size: 13px;
	}
	.md :global(img) {
		max-width: 100%;
	}
	.md :global(table) {
		border-collapse: collapse;
	}
	.md :global(th),
	.md :global(td) {
		border: 1px solid var(--border);
		padding: 6px 10px;
	}
</style>
