<script>
	import { RotateCcw, Trash2 } from '@lucide/svelte';
	import FileBrowser from '#lib/components/FileBrowser.svelte';
	import { api } from '#lib/api.js';
	import { toast, toastError, changes, bump } from '#lib/state.svelte.js';
	import { confirm } from '#lib/dialog.svelte.js';
	import { formatDate } from '#lib/format.js';

	let items = $state([]);
	let loading = $state(true);

	$effect(() => {
		changes.version;
		api('/api/trash')
			.then((list) => (items = list))
			.catch(toastError)
			.finally(() => (loading = false));
	});

	async function restore(sel) {
		await Promise.allSettled(sel.map((i) => api(`/api/trash/${i.id}/restore`, { method: 'POST' })));
		toast(`Restored ${sel.length} item${sel.length > 1 ? 's' : ''}`);
		bump();
	}

	async function purge(sel) {
		const ok = await confirm(`Delete ${sel.length === 1 ? `“${sel[0].name}”` : `${sel.length} items`} forever?`, {
			message: 'This cannot be undone.',
			confirm: 'Delete forever',
			danger: true
		});
		if (!ok) return;
		await Promise.allSettled(sel.map((i) => api(`/api/trash/${i.id}`, { method: 'DELETE' })));
		bump();
	}

	async function emptyTrash() {
		const ok = await confirm('Empty trash?', { message: 'All items in the trash will be deleted forever.', confirm: 'Empty trash', danger: true });
		if (!ok) return;
		await api('/api/trash', { method: 'DELETE' }).catch(toastError);
		bump();
	}

	const actions = () => [
		{ label: 'Restore', icon: RotateCcw, run: restore },
		{ label: 'Delete forever', icon: Trash2, run: purge, key: 'delete', danger: true }
	];
</script>

<svelte:head><title>Trash · Drivn</title></svelte:head>

<div class="head">
	<h1>Trash</h1>
	{#if items.length}<button class="btn" onclick={emptyTrash}>Empty trash</button>{/if}
</div>
<FileBrowser
	{items}
	{loading}
	{actions}
	onopen={(i) => restore([i])}
	column={{ label: 'Trashed', value: (i) => formatDate(i.trashed_at) }}
	empty="Trash is empty"
/>

<style>
	.head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		margin: 8px 16px 0;
	}
	h1 {
		font-size: 22px;
		font-weight: 400;
		margin: 0;
	}
</style>
