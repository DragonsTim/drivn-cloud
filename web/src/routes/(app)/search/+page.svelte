<script>
	import { page } from '$app/state';
	import DriveView from '#lib/components/DriveView.svelte';
	import { api } from '#lib/api.js';

	const q = $derived(page.url.searchParams.get('q') || '');
</script>

<svelte:head><title>{q} · Search · Drivn</title></svelte:head>

<h1 class="title">Results for “{q}”</h1>
<DriveView
	load={() => api(`/api/search?q=${encodeURIComponent(q)}`)}
	column={{ label: 'Location', value: (i) => 'My Drive/' + i.path }}
	empty="No files match your search"
/>

<style>
	.title {
		font-size: 22px;
		font-weight: 400;
		margin: 8px 16px 0;
	}
</style>
