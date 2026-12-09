<script>
	// Basic PPTX preview without the office module: slide text and pictures, no layout.
	import JSZip from 'jszip';

	let { url } = $props();
	let slides = $state([]);
	let error = $state(null);
	const objectUrls = [];

	const A = 'http://schemas.openxmlformats.org/drawingml/2006/main';
	const R = 'http://schemas.openxmlformats.org/package/2006/relationships';

	$effect(() => {
		(async () => {
			const res = await fetch(url);
			if (!res.ok) throw new Error(res.statusText);
			const zip = await JSZip.loadAsync(await res.arrayBuffer());
			const names = Object.keys(zip.files)
				.filter((n) => /^ppt\/slides\/slide\d+\.xml$/.test(n))
				.sort((a, b) => a.match(/\d+/)[0] - b.match(/\d+/)[0]);
			const parser = new DOMParser();
			const out = [];
			for (const name of names) {
				const xml = parser.parseFromString(await zip.file(name).async('text'), 'application/xml');
				const paragraphs = [...xml.getElementsByTagNameNS(A, 'p')]
					.map((p) => [...p.getElementsByTagNameNS(A, 't')].map((t) => t.textContent).join(''))
					.filter((t) => t.trim());
				const images = [];
				const rels = zip.file(name.replace('slides/', 'slides/_rels/') + '.rels');
				if (rels) {
					const relXml = parser.parseFromString(await rels.async('text'), 'application/xml');
					for (const rel of relXml.getElementsByTagNameNS(R, 'Relationship')) {
						if (!rel.getAttribute('Type').endsWith('/image')) continue;
						const target = 'ppt/' + rel.getAttribute('Target').replace(/^\.\.\//, '');
						const file = zip.file(target);
						if (file && /\.(png|jpe?g|gif|webp|svg)$/i.test(target)) {
							const u = URL.createObjectURL(await file.async('blob'));
							objectUrls.push(u);
							images.push(u);
						}
					}
				}
				out.push({ title: paragraphs[0] || '', body: paragraphs.slice(1), images });
			}
			slides = out;
		})().catch((e) => (error = e.message));
		return () => objectUrls.forEach(URL.revokeObjectURL);
	});
</script>

<div class="pptx">
	<p class="note muted">Basic preview. Enable the office module for full-fidelity slides.</p>
	{#if error}<p class="error">Could not open presentation: {error}</p>{/if}
	{#each slides as s, i}
		<article class="slide" aria-label="Slide {i + 1}">
			<span class="num">{i + 1}</span>
			{#if s.title}<h3>{s.title}</h3>{/if}
			<div class="content">
				{#if s.body.length}
					<ul>{#each s.body as line}<li>{line}</li>{/each}</ul>
				{/if}
				{#if s.images.length}
					<div class="images">{#each s.images as src}<img {src} alt="" />{/each}</div>
				{/if}
			</div>
		</article>
	{/each}
</div>

<style>
	.pptx {
		height: 100%;
		overflow: auto;
		padding: 16px;
		display: grid;
		justify-items: center;
		align-content: start;
		gap: 16px;
	}
	.note {
		margin: 0;
	}
	.slide {
		position: relative;
		width: min(900px, 100%);
		aspect-ratio: 16 / 9;
		background: white;
		color: #202124;
		box-shadow: var(--shadow);
		padding: 4% 6%;
		overflow: hidden;
		display: flex;
		flex-direction: column;
	}
	.num {
		position: absolute;
		right: 12px;
		bottom: 8px;
		color: #80868b;
		font-size: 12px;
	}
	h3 {
		margin: 0 0 3%;
		font-size: clamp(16px, 3vw, 30px);
	}
	.content {
		flex: 1;
		display: flex;
		gap: 4%;
		min-height: 0;
	}
	ul {
		flex: 1;
		margin: 0;
		font-size: clamp(11px, 1.6vw, 18px);
	}
	.images {
		flex: 1;
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
		align-content: flex-start;
	}
	.images img {
		max-width: 100%;
		max-height: 100%;
		object-fit: contain;
	}
</style>
