<script>
	import * as pdfjs from 'pdfjs-dist';
	import workerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url';

	pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;

	let { url } = $props();
	let pages = $state([]); // [{width, height}] at scale 1
	let error = $state(null);
	let el = $state();
	let doc = null;

	$effect(() => {
		const task = pdfjs.getDocument({ url, withCredentials: true });
		task.promise
			.then(async (d) => {
				doc = d;
				const sizes = [];
				for (let n = 1; n <= d.numPages; n++) {
					const vp = (await d.getPage(n)).getViewport({ scale: 1 });
					sizes.push({ width: vp.width, height: vp.height });
				}
				pages = sizes;
			})
			.catch((e) => (error = e.message));
		return () => {
			task.destroy();
			doc = null;
		};
	});

	/** Renders a page only once it scrolls into view, so big PDFs stay light. */
	function lazyPage(canvas, n) {
		const observer = new IntersectionObserver(
			async ([entry]) => {
				if (!entry.isIntersecting || !doc) return;
				observer.disconnect();
				const page = await doc.getPage(n);
				const base = page.getViewport({ scale: 1 });
				const scale = (canvas.parentElement.clientWidth / base.width) * devicePixelRatio;
				const viewport = page.getViewport({ scale });
				canvas.width = viewport.width;
				canvas.height = viewport.height;
				await page.render({ canvas, viewport }).promise.catch(() => {});
			},
			{ root: el, rootMargin: '600px' }
		);
		observer.observe(canvas);
		return { destroy: () => observer.disconnect() };
	}
</script>

<div class="pdf" bind:this={el}>
	{#if error}
		<p class="error">Could not open PDF: {error}</p>
	{/if}
	{#each pages as p, i}
		<div class="page" style:aspect-ratio="{p.width} / {p.height}">
			<canvas use:lazyPage={i + 1} aria-label="Page {i + 1}"></canvas>
		</div>
	{/each}
</div>

<style>
	.pdf {
		height: 100%;
		overflow: auto;
		padding: 16px;
		display: grid;
		justify-items: center;
		align-content: start;
		gap: 16px;
	}
	.page {
		width: min(900px, 100%);
		background: white;
		box-shadow: var(--shadow);
	}
	canvas {
		width: 100%;
		height: 100%;
		display: block;
	}
</style>
