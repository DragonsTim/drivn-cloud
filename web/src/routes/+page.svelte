<script>
	let status = $state('checking…');

	fetch('/api/health')
		.then((res) => (status = res.ok ? 'online' : `error ${res.status}`))
		.catch(() => (status = 'offline'));
</script>

<main>
	<h1>Drivn</h1>
	<p>Server: {status}</p>
</main>
