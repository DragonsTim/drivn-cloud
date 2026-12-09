import { goto } from '$app/navigation';

export class ApiError extends Error {
	constructor(status, message) {
		super(message);
		this.status = status;
	}
}

/** JSON API call. Throws ApiError; redirects to /login when the session is gone. */
export async function api(path, { method = 'GET', body } = {}) {
	const res = await fetch(path, {
		method,
		headers: body !== undefined ? { 'content-type': 'application/json' } : {},
		body: body !== undefined ? JSON.stringify(body) : undefined
	});
	if (!res.ok) {
		let message = res.statusText;
		try {
			message = (await res.json()).error || message;
		} catch {}
		if (res.status === 401 && !path.startsWith('/api/auth/login') && !path.startsWith('/api/public')) {
			goto('/login');
		}
		throw new ApiError(res.status, message);
	}
	const text = await res.text();
	return text ? JSON.parse(text) : null;
}

export const contentUrl = (item, download = false) =>
	`/api/files/${item.id}/content${download ? '?download=true' : ''}`;
export const thumbUrl = (item) => `/api/files/${item.id}/thumbnail?v=${item.modified_at}`;
