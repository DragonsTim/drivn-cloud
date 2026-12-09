<script>
	import { X, Download, ChevronLeft, ChevronRight, SquarePen, Share2 } from '@lucide/svelte';
	import { goto } from '$app/navigation';
	import FileIcon from './FileIcon.svelte';
	import OfficeFrame from './OfficeFrame.svelte';
	import { viewerKind, canEditInOffice, formatSize } from '#lib/format.js';
	import { session } from '#lib/state.svelte.js';

	/** items: files to page through; url(item, download) builds content URLs (authed or public). */
	let { items, index = $bindable(), url, onclose, onshare = null, canEdit = false } = $props();

	const item = $derived(items[index]);
	const kind = $derived(viewerKind(item, session.office));
	const loaders = {
		pdf: () => import('./viewers/Pdf.svelte'),
		docx: () => import('./viewers/Docx.svelte'),
		sheet: () => import('./viewers/Sheet.svelte'),
		pptx: () => import('./viewers/Pptx.svelte'),
		markdown: () => import('./viewers/Markdown.svelte'),
		text: () => import('./viewers/Text.svelte')
	};

	function step(d) {
		const n = index + d;
		if (n >= 0 && n < items.length) index = n;
	}

	function onkeydown(e) {
		if (e.key === 'Escape') onclose();
		else if (e.key === 'ArrowLeft' && !['text', 'sheet', 'pdf', 'docx'].includes(kind)) step(-1);
		else if (e.key === 'ArrowRight' && !['text', 'sheet', 'pdf', 'docx'].includes(kind)) step(1);
	}
</script>

<svelte:window {onkeydown} />

<div class="viewer" role="dialog" aria-modal="true" aria-label={item.name}>
	<header>
		<button class="icon-btn" onclick={onclose} aria-label="Close"><X size={20} /></button>
		<FileIcon {item} />
		<span class="name" title={item.name}>{item.name}</span>
		<span class="muted size">{formatSize(item.size)}</span>
		{#if canEdit && canEditInOffice(item, session.office)}
			<button class="btn" onclick={() => goto(`/edit/${item.id}`)}><SquarePen size={16} /> Open in editor</button>
		{/if}
		{#if onshare}
			<button class="icon-btn" onclick={() => onshare(item)} aria-label="Share"><Share2 size={20} /></button>
		{/if}
		<a class="icon-btn" href={url(item, true)} download aria-label="Download"><Download size={20} /></a>
	</header>

	<div class="body">
		{#if index > 0}
			<button class="nav prev" onclick={() => step(-1)} aria-label="Previous"><ChevronLeft size={28} /></button>
		{/if}
		{#key item.id}
			<div class="content">
				{#if kind === 'image'}
					<img src={url(item)} alt={item.name} />
				{:else if kind === 'video'}
					<!-- svelte-ignore a11y_media_has_caption -->
					<video src={url(item)} controls autoplay></video>
				{:else if kind === 'audio'}
					<audio src={url(item)} controls autoplay></audio>
				{:else if kind === 'office'}
					<OfficeFrame fileId={item.id} action="view" />
				{:else if loaders[kind]}
					{#await loaders[kind]()}
						<p class="muted center">Loading preview…</p>
					{:then m}
						<m.default url={url(item)} {item} />
					{/await}
				{:else}
					<div class="none">
						<FileIcon {item} size={64} />
						<p>No preview available</p>
						<a class="btn primary" href={url(item, true)} download><Download size={16} /> Download</a>
					</div>
				{/if}
			</div>
		{/key}
		{#if index < items.length - 1}
			<button class="nav next" onclick={() => step(1)} aria-label="Next"><ChevronRight size={28} /></button>
		{/if}
	</div>
</div>

<style>
	.viewer {
		position: fixed;
		inset: 0;
		z-index: 700;
		background: rgba(20, 20, 22, 0.92);
		display: flex;
		flex-direction: column;
		color: #e8eaed;
	}
	header {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 8px 16px;
	}
	header .icon-btn {
		color: #e8eaed;
	}
	header .icon-btn:hover {
		background: rgba(255, 255, 255, 0.1);
	}
	.name {
		font-size: 16px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.size {
		flex: 1;
		color: #9aa0a6;
	}
	.body {
		flex: 1;
		min-height: 0;
		position: relative;
		display: flex;
	}
	.content {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		color: var(--text);
	}
	.content > :global(*) {
		flex: 1;
		min-height: 0;
	}
	img,
	video {
		max-width: 100%;
		max-height: 100%;
		object-fit: contain;
		margin: auto;
		flex: none !important;
	}
	audio {
		margin: auto;
		flex: none !important;
		width: min(500px, 90%);
	}
	.nav {
		position: absolute;
		top: 50%;
		transform: translateY(-50%);
		z-index: 2;
		width: 48px;
		height: 48px;
		border-radius: 50%;
		border: none;
		background: rgba(0, 0, 0, 0.5);
		color: white;
		cursor: pointer;
		display: grid;
		place-items: center;
	}
	.prev {
		left: 16px;
	}
	.next {
		right: 16px;
	}
	.none,
	.center {
		margin: auto;
		display: grid;
		justify-items: center;
		gap: 12px;
		color: #e8eaed;
		flex: none !important;
	}
</style>
