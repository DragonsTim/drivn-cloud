<script>
	import '../app.css';
	import DialogHost from '#lib/components/DialogHost.svelte';
	import Toasts from '#lib/components/Toasts.svelte';

	let { children } = $props();
</script>

{@render children()}
<DialogHost />
<Toasts />
