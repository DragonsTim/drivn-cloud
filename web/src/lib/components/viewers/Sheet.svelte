<script>
	import * as XLSX from 'xlsx';
	import DOMPurify from 'dompurify';

	const MAX_ROWS = 5000;
	let { url } = $props();
	let book = $state(null);
	let active = $state(0);
	let error = $state(null);

	$effect(() => {
		fetch(url)
			.then((r) => (r.ok ? r.arrayBuffer() : Promise.reject(new Error(r.statusText))))
			.then((buf) => (book = XLSX.read(buf, { sheetRows: MAX_ROWS + 1, dense: true })))
			.catch((e) => (error = e.message));
	});

	const html = $derived.by(() => {
		if (!book) return '';
		const sheet = book.Sheets[book.SheetNames[active]];
		return DOMPurify.sanitize(XLSX.utils.sheet_to_html(sheet, { header: '', footer: '' }));
	});
</script>

<div class="sheet">
	{#if error}<p class="error">Could not open spreadsheet: {error}</p>{/if}
	<div class="table">{@html html}</div>
	{#if book && book.SheetNames.length > 1}
		<div class="tabs" role="tablist">
			{#each book.SheetNames as name, i}
				<button role="tab" aria-selected={i === active} class:on={i === active} onclick={() => (active = i)}>{name}</button>
			{/each}
		</div>
	{/if}
</div>

<style>
	.sheet {
		height: 100%;
		display: flex;
		flex-direction: column;
		background: var(--bg);
	}
	.table {
		flex: 1;
		overflow: auto;
	}
	.table :global(table) {
		border-collapse: collapse;
		font-size: 13px;
	}
	.table :global(td) {
		border: 1px solid var(--border);
		padding: 4px 8px;
		white-space: nowrap;
		max-width: 400px;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.table :global(tr:first-child td) {
		background: var(--bg-alt);
		font-weight: 500;
	}
	.tabs {
		display: flex;
		gap: 2px;
		border-top: 1px solid var(--border);
		overflow-x: auto;
	}
	.tabs button {
		border: none;
		background: none;
		padding: 8px 16px;
		cursor: pointer;
		border-bottom: 3px solid transparent;
	}
	.tabs button.on {
		border-bottom-color: var(--accent);
		font-weight: 500;
	}
</style>
