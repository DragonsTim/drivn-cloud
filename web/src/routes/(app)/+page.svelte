<script>
	import DriveView from '#lib/components/DriveView.svelte';
	import { api } from '#lib/api.js';
</script>

<svelte:head><title>My Drive · Drivn</title></svelte:head>

<h1 class="title">My Drive</h1>
<DriveView load={() => api('/api/files')} folderId={null} empty="Drop files here or use the New button" />

<style>
	.title {
		font-size: 22px;
		font-weight: 400;
		margin: 8px 16px 0;
	}
</style>
