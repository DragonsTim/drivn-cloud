<script>
	import { Download, Lock, ChevronRight } from '@lucide/svelte';
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import FileBrowser from '#lib/components/FileBrowser.svelte';
	import Viewer from '#lib/components/Viewer.svelte';
	import { api } from '#lib/api.js';
	import { formatSize } from '#lib/format.js';

	const token = $derived(page.params.token);
	const base = $derived(`/api/public/${token}`);
	let info = $state(null);
	let error = $state('');
	let password = $state('');
	let items = $state([]);
	let trail = $state([]); // folders opened below the shared root
	let viewerIndex = $state(null);
	let order = $state([]);

	const url = (item, download = false) => `${base}/files/${item.id}/content${download ? '?download=true' : ''}`;
	const zipUrl = (sel) => `${base}/zip?ids=${sel.map((i) => i.id).join(',')}`;
	function download(sel) {
		const a = document.createElement('a');
		a.href = sel.length === 1 && !sel[0].is_dir ? url(sel[0], true) : zipUrl(sel);
		a.click();
	}
	const files = $derived(order.filter((i) => !i.is_dir));
	const folder = $derived(trail.at(-1)?.id ?? info?.item?.id);

	async function load() {
		try {
			info = await api(base);
		} catch (e) {
			error = e.status === 404 ? 'This link does not exist or has expired.' : e.message;
		}
	}

	$effect(() => {
		load();
	});

	$effect(() => {
		if (info?.item?.is_dir && folder) {
			api(`${base}/files?parent=${folder}`).then((list) => (items = list)).catch((e) => (error = e.message));
		}
	});

	async function unlock(e) {
		e.preventDefault();
		try {
			await api(`${base}/unlock`, { method: 'POST', body: { password } });
			error = '';
			load();
		} catch (err) {
			error = err.message;
		}
	}

	function open(item) {
		if (item.is_dir) trail = [...trail, item];
		else viewerIndex = files.findIndex((f) => f.id === item.id);
	}
</script>

<svelte:head><title>{info?.item?.name ?? 'Shared'} · Drivn</title></svelte:head>

<div class="public">
	<header>
		<span class="logo" aria-hidden="true"></span>
		<strong>Drivn</strong>
		{#if info?.item}<span class="muted">· Shared {info.item.is_dir ? 'folder' : 'file'}</span>{/if}
	</header>

	{#if info?.password_required}
		<form class="card lock" onsubmit={unlock}>
			<Lock size={32} />
			<h1>This link is password protected</h1>
			<input class="input" type="password" bind:value={password} placeholder="Password" required aria-label="Password" />
			{#if error}<p class="error" role="alert">{error}</p>{/if}
			<button class="btn primary">Open</button>
		</form>
	{:else if error}
		<p class="card center">{error}</p>
	{:else if info?.item && !info.item.is_dir}
		<Viewer items={[info.item]} index={0} {url} onclose={() => goto('/')} />
	{:else if info?.item}
		<div class="card folder">
			<nav class="crumbs">
				<button onclick={() => (trail = [])}>{info.item.name}</button>
				{#each trail as t, i (t.id)}
					<ChevronRight size={18} />
					<button onclick={() => (trail = trail.slice(0, i + 1))}>{t.name}</button>
				{/each}
				<a class="btn zip" href={zipUrl([trail.at(-1) ?? info.item])}><Download size={16} /> Download all</a>
			</nav>
			<FileBrowser
				{items}
				onopen={open}
				thumb={(i) => (i.mime?.startsWith('image/') || i.mime === 'application/pdf' ? `${base}/files/${i.id}/thumbnail` : null)}
				actions={(sel) => [{ label: sel.length > 1 || sel[0].is_dir ? 'Download as ZIP' : 'Download', icon: Download, run: download }]}
				empty="This folder is empty"
				bind:order
			/>
		</div>
		{#if viewerIndex !== null}
			<Viewer items={files} bind:index={viewerIndex} {url} onclose={() => (viewerIndex = null)} />
		{/if}
	{/if}
</div>

<style>
	.zip {
		margin-left: auto;
		text-decoration: none;
	}
	.public {
		min-height: 100vh;
		display: flex;
		flex-direction: column;
	}
	header {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 12px 24px;
		font-size: 18px;
	}
	.logo {
		width: 28px;
		height: 28px;
		border-radius: 7px;
		background: #1a73e8 url("data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><path d='M9 22l7-12 7 12z' fill='white'/></svg>") center/contain;
	}
	.lock {
		margin: 10vh auto;
		width: min(400px, calc(100% - 32px));
		display: grid;
		justify-items: center;
		gap: 16px;
		text-align: center;
	}
	.lock h1 {
		font-size: 18px;
		font-weight: 500;
		margin: 0;
	}
	.center {
		margin: 10vh auto;
	}
	.folder {
		flex: 1;
		margin: 0 16px;
		padding: 8px;
		display: flex;
		flex-direction: column;
		height: calc(100vh - 70px);
	}
	.crumbs {
		display: flex;
		align-items: center;
		gap: 4px;
		font-size: 20px;
		padding: 4px 8px;
	}
	.crumbs button {
		border: none;
		background: none;
		cursor: pointer;
		padding: 2px 10px;
		border-radius: 999px;
	}
	.crumbs button:hover {
		background: var(--bg-hover);
	}
</style>
