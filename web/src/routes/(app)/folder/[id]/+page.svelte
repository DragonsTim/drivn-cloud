<script>
	import { ChevronRight } from '@lucide/svelte';
	import { page } from '$app/state';
	import DriveView from '#lib/components/DriveView.svelte';
	import { api } from '#lib/api.js';
	import { changes, toastError } from '#lib/state.svelte.js';

	const id = $derived(Number(page.params.id));
	let info = $state(null);

	$effect(() => {
		changes.version;
		api(`/api/files/${id}`)
			.then((i) => (info = i))
			.catch(toastError);
	});
</script>

<svelte:head><title>{info?.name ?? 'Folder'} · Drivn</title></svelte:head>

<nav class="crumbs" aria-label="Breadcrumb">
	{#if info}
		<a href={info.owned ? '/' : '/shared'}>{info.owned ? 'My Drive' : 'Shared with me'}</a>
		{#each info.path as c (c.id)}
			<ChevronRight size={18} />
			<a href="/folder/{c.id}">{c.name}</a>
		{/each}
		<ChevronRight size={18} />
		<span aria-current="page">{info.name}</span>
	{/if}
</nav>
{#key id}
	<DriveView
		load={() => api(`/api/files?parent=${id}`)}
		folderId={info && info.access !== 'view' ? id : undefined}
		editable={info?.access === 'edit'}
		empty={info && info.access !== 'view' ? 'Drop files here or use the New button' : 'This folder is empty'}
	/>
{/key}

<style>
	.crumbs {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 4px;
		margin: 8px 8px 0;
		font-size: 22px;
		min-height: 40px;
		color: var(--text-muted);
	}
	.crumbs a {
		color: var(--text-muted);
		text-decoration: none;
		padding: 2px 10px;
		border-radius: 999px;
	}
	.crumbs a:hover {
		background: var(--bg-hover);
	}
	.crumbs span {
		color: var(--text);
		padding: 2px 10px;
	}
</style>
