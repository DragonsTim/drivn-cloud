/**
 * Resumable chunked uploads. Each file is sent in 8 MiB chunks; after a network error the
 * client asks the server how much it has and continues from there.
 */
import { api } from './api.js';
import { bump } from './state.svelte.js';

const CHUNK = 8 * 1024 * 1024;
const PARALLEL = 3;
const MAX_RETRIES = 8;

export const uploads = $state({ items: [] });
let nextId = 0;

/** Queues files; `entries` are {file, parentId, path?: string[] (sub-folders to create)}. */
export function enqueue(entries) {
	for (const { file, parentId, path = [] } of entries) {
		uploads.items.push({
			key: ++nextId,
			file,
			name: file.name,
			size: file.size,
			parentId,
			path,
			received: 0,
			status: 'queued', // queued | uploading | done | error | cancelled
			error: null,
			id: null
		});
	}
	pump();
}

export function cancel(item) {
	item.status = 'cancelled';
	item.xhr?.abort();
	if (item.id) api(`/api/uploads/${item.id}`, { method: 'DELETE' }).catch(() => {});
}

export function clearFinished() {
	uploads.items = uploads.items.filter((i) => i.status === 'queued' || i.status === 'uploading');
}

export function retry(item) {
	item.status = 'queued';
	item.error = null;
	pump();
}

function pump() {
	const running = uploads.items.filter((i) => i.status === 'uploading').length;
	const next = uploads.items.filter((i) => i.status === 'queued').slice(0, PARALLEL - running);
	for (const item of next) run(item);
}

// Folder ids created for folder uploads, keyed by "parentId/name".
const folderCache = new Map();

async function ensureFolder(parentId, name) {
	const key = `${parentId ?? 'root'}/${name}`;
	if (folderCache.has(key)) return folderCache.get(key);
	const promise = (async () => {
		try {
			const f = await api('/api/folders', { method: 'POST', body: { parent_id: parentId, name } });
			return f.id;
		} catch (e) {
			if (e.status !== 409) throw e;
			// Already exists: reuse it.
			const list = await api(`/api/files${parentId ? `?parent=${parentId}` : ''}`);
			const existing = list.find((f) => f.is_dir && f.name.toLowerCase() === name.toLowerCase());
			if (!existing) throw e;
			return existing.id;
		}
	})();
	folderCache.set(key, promise);
	promise.catch(() => folderCache.delete(key));
	return promise;
}

function sendChunk(item, offset, blob) {
	return new Promise((resolve, reject) => {
		const xhr = new XMLHttpRequest();
		item.xhr = xhr;
		xhr.open('PATCH', `/api/uploads/${item.id}?offset=${offset}`);
		xhr.upload.onprogress = (e) => {
			item.received = offset + e.loaded;
		};
		xhr.onload = () => {
			let body = null;
			try {
				body = JSON.parse(xhr.responseText);
			} catch {}
			if (xhr.status >= 200 && xhr.status < 300) resolve(body);
			else reject(Object.assign(new Error(body?.error || xhr.statusText), { status: xhr.status }));
		};
		xhr.onerror = () => reject(Object.assign(new Error('network error'), { status: 0 }));
		xhr.onabort = () => reject(Object.assign(new Error('cancelled'), { status: -1 }));
		xhr.send(blob);
	});
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function run(item) {
	item.status = 'uploading';
	try {
		let parent = item.parentId;
		for (const dir of item.path) parent = await ensureFolder(parent, dir);
		if (!item.id) {
			const res = await api('/api/uploads', {
				method: 'POST',
				body: { parent_id: parent, name: item.name, size: item.size }
			});
			item.id = res.id;
			if (res.file) return finish(item);
		}
		let retries = 0;
		while (item.received < item.size) {
			if (item.status === 'cancelled') return;
			const offset = item.received;
			try {
				const res = await sendChunk(item, offset, item.file.slice(offset, offset + CHUNK));
				item.received = res.received;
				retries = 0;
				if (res.file) return finish(item);
			} catch (e) {
				if (item.status === 'cancelled') return;
				// 4xx other than 409 (offset mismatch) won't get better by retrying.
				if ((e.status >= 400 && e.status < 500 && e.status !== 409) || ++retries > MAX_RETRIES) throw e;
				await sleep(Math.min(1000 * 2 ** retries, 15000));
				// Resync with what the server actually has.
				const status = await api(`/api/uploads/${item.id}`).catch(() => null);
				item.received = status ? status.received : offset;
			}
		}
	} catch (e) {
		if (item.status !== 'cancelled') {
			item.status = 'error';
			item.error = e.message;
		}
	} finally {
		item.xhr = null;
		pump();
	}
}

function finish(item) {
	item.status = 'done';
	item.received = item.size;
	bump();
}

/** Collects files from a drop event, including whole folders (as relative paths). */
export async function filesFromDrop(dataTransfer, parentId) {
	const entries = [...dataTransfer.items].map((i) => i.webkitGetAsEntry?.()).filter(Boolean);
	if (!entries.length) return [...dataTransfer.files].map((file) => ({ file, parentId }));
	const out = [];
	async function walk(entry, path) {
		if (entry.isFile) {
			const file = await new Promise((res, rej) => entry.file(res, rej));
			out.push({ file, parentId, path });
		} else if (entry.isDirectory) {
			const reader = entry.createReader();
			let batch;
			do {
				batch = await new Promise((res, rej) => reader.readEntries(res, rej));
				for (const child of batch) await walk(child, [...path, entry.name]);
			} while (batch.length);
		}
	}
	for (const e of entries) await walk(e, []);
	return out;
}

/** Files from an <input type=file webkitdirectory>, keeping their folder structure. */
export function filesFromInput(fileList, parentId) {
	return [...fileList].map((file) => {
		const parts = (file.webkitRelativePath || file.name).split('/');
		return { file, parentId, path: parts.slice(0, -1) };
	});
}
