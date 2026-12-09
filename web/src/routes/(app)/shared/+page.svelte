<script>
	import DriveView from '#lib/components/DriveView.svelte';
	import { api } from '#lib/api.js';
</script>

<svelte:head><title>Shared with me · Drivn</title></svelte:head>

<h1 class="title">Shared with me</h1>
<DriveView load={() => api('/api/shared')} column={{ label: 'Owner', value: (i) => i.owner }} empty="Nothing has been shared with you yet" />

<style>
	.title {
		font-size: 22px;
		font-weight: 400;
		margin: 8px 16px 0;
	}
</style>
