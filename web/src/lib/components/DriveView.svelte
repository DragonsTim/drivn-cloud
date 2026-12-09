<script>
	import { Download, Share2, Pencil, FolderInput, Trash2, ExternalLink } from '@lucide/svelte';
	import { goto } from '$app/navigation';
	import FileBrowser from './FileBrowser.svelte';
	import Viewer from './Viewer.svelte';
	import ShareDialog from './ShareDialog.svelte';
	import MoveDialog from './MoveDialog.svelte';
	import { api, contentUrl, thumbUrl } from '#lib/api.js';
	import { session, changes, toast, toastError, bump } from '#lib/state.svelte.js';
	import { prompt, confirm } from '#lib/dialog.svelte.js';
	import { enqueue, filesFromDrop } from '#lib/upload.svelte.js';

	/**
	 * load() -> Promise<items>; folderId: where drops upload to (undefined = no uploads);
	 * column: extra list column; empty: text when there's nothing.
	 */
	let { load, folderId = undefined, column = null, empty } = $props();

	let items = $state([]);
	let loading = $state(true);
	let viewerIndex = $state(null);
	let sharing = $state(null);
	let moving = $state(null);
	let order = $state([]);

	const files = $derived(order.filter((i) => !i.is_dir));
	const owned = (i) => i.owner_id === session.user?.id;

	$effect(() => {
		changes.version; // reload when files change elsewhere (uploads, new folder)
		loading = true;
		load()
			.then((list) => (items = list))
			.catch(toastError)
			.finally(() => (loading = false));
	});

	function open(item) {
		if (item.is_dir) goto(`/folder/${item.id}`);
		else viewerIndex = files.findIndex((f) => f.id === item.id);
	}

	function download(sel) {
		for (const f of sel.filter((i) => !i.is_dir)) {
			const a = document.createElement('a');
			a.href = contentUrl(f, true);
			a.download = f.name;
			a.click();
		}
	}

	async function rename([item]) {
		const name = await prompt('Rename', { value: item.name, confirm: 'Rename' });
		if (!name || name === item.name) return;
		try {
			await api(`/api/files/${item.id}`, { method: 'PATCH', body: { name } });
			bump();
		} catch (e) {
			toastError(e);
		}
	}

	async function moveTo(ids, parentId) {
		const results = await Promise.allSettled(
			ids.map((id) => api(`/api/files/${id}`, { method: 'PATCH', body: { parent_id: parentId } }))
		);
		const failed = results.filter((r) => r.status === 'rejected');
		if (failed.length) toastError(failed[0].reason);
		else toast(`Moved ${ids.length} item${ids.length > 1 ? 's' : ''}`);
		bump();
	}

	async function trash(sel) {
		await Promise.allSettled(sel.map((i) => api(`/api/files/${i.id}`, { method: 'DELETE' })));
		toast(`${sel.length} item${sel.length > 1 ? 's' : ''} moved to trash`);
		bump();
	}

	function actions(sel) {
		const single = sel.length === 1;
		const allOwned = sel.every(owned);
		const hasFiles = sel.some((i) => !i.is_dir);
		return [
			single && { label: 'Open', icon: ExternalLink, run: () => open(sel[0]) },
			hasFiles && { label: 'Download', icon: Download, run: download },
			single && allOwned && { label: 'Share', icon: Share2, run: () => (sharing = sel[0]) },
			single && allOwned && { label: 'Rename', icon: Pencil, run: rename, key: 'rename' },
			allOwned && { label: 'Move', icon: FolderInput, run: () => (moving = sel) },
			allOwned && { label: 'Move to trash', icon: Trash2, run: trash, key: 'delete', danger: true }
		].filter(Boolean);
	}

	async function ondropfiles(dt) {
		enqueue(await filesFromDrop(dt, folderId));
	}
</script>

<FileBrowser
	{items}
	{loading}
	{actions}
	onopen={open}
	ondropfiles={folderId !== undefined ? ondropfiles : null}
	onmove={folderId !== undefined ? (ids, folder) => moveTo(ids, folder.id) : null}
	{column}
	thumb={(i) => (i.mime?.startsWith('image/') ? thumbUrl(i) : null)}
	{empty}
	bind:order
/>

{#if viewerIndex !== null && files[viewerIndex]}
	<Viewer
		items={files}
		bind:index={viewerIndex}
		url={contentUrl}
		canEdit={owned(files[viewerIndex])}
		onshare={owned(files[viewerIndex]) ? (i) => (sharing = i) : null}
		onclose={() => (viewerIndex = null)}
	/>
{/if}
{#if sharing}
	<ShareDialog item={sharing} onclose={() => (sharing = null)} />
{/if}
{#if moving}
	<MoveDialog items={moving} onpick={(pid) => moveTo(moving.map((i) => i.id), pid)} onclose={() => (moving = null)} />
{/if}
