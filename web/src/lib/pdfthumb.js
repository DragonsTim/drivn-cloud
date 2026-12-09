import { contentUrl } from './api.js';

const tried = new Set();
let queue = Promise.resolve(false);

/**
 * The server has no PDF renderer, so the browser renders page 1 and stores it as the file's
 * thumbnail. One at a time, once per file and session. Resolves true when a thumbnail was stored.
 */
export function makePdfThumb(item) {
	if (tried.has(item.id)) return Promise.resolve(false);
	tried.add(item.id);
	queue = queue.then(() => render(item)).catch(() => false);
	return queue;
}

async function render(item) {
	const pdfjs = await import('pdfjs-dist');
	const { default: workerUrl } = await import('pdfjs-dist/build/pdf.worker.min.mjs?url');
	pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;
	const task = pdfjs.getDocument({ url: contentUrl(item), withCredentials: true });
	try {
		const doc = await task.promise;
		const page = await doc.getPage(1);
		const base = page.getViewport({ scale: 1 });
		const viewport = page.getViewport({ scale: 640 / Math.max(base.width, base.height) });
		const canvas = document.createElement('canvas');
		canvas.width = viewport.width;
		canvas.height = viewport.height;
		await page.render({ canvas, viewport, background: '#ffffff' }).promise;
		const blob = await new Promise((resolve) => canvas.toBlob(resolve, 'image/jpeg', 0.85));
		const res = await fetch(`/api/files/${item.id}/thumbnail`, { method: 'PUT', body: blob });
		return res.ok;
	} finally {
		task.destroy();
	}
}
