<script>
	import { renderAsync } from 'docx-preview';

	let { url } = $props();
	let el = $state();
	let error = $state(null);

	$effect(() => {
		let cancelled = false;
		fetch(url)
			.then((r) => (r.ok ? r.blob() : Promise.reject(new Error(r.statusText))))
			.then((blob) => !cancelled && renderAsync(blob, el, undefined, { inWrapper: true, ignoreLastRenderedPageBreak: true }))
			.catch((e) => (error = e.message));
		return () => {
			cancelled = true;
			el?.replaceChildren();
		};
	});
</script>

{#if error}<p class="error">Could not open document: {error}</p>{/if}
<div class="docx" bind:this={el}></div>

<style>
	.docx {
		height: 100%;
		overflow: auto;
	}
	.docx :global(.docx-wrapper) {
		background: transparent;
		padding: 16px;
	}
	.docx :global(.docx-wrapper > section.docx) {
		box-shadow: var(--shadow);
		max-width: 100%;
	}
</style>
