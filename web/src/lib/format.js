export function formatSize(bytes) {
	if (bytes == null) return '';
	const units = ['B', 'KB', 'MB', 'GB', 'TB'];
	let i = 0;
	let n = bytes;
	while (n >= 1024 && i < units.length - 1) {
		n /= 1024;
		i++;
	}
	return `${i === 0 ? n : n.toFixed(n < 10 ? 1 : 0)} ${units[i]}`;
}

export function formatDate(unix) {
	const d = new Date(unix * 1000);
	const now = new Date();
	if (d.toDateString() === now.toDateString()) {
		return d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
	}
	return d.toLocaleDateString(undefined, {
		day: 'numeric',
		month: 'short',
		year: d.getFullYear() === now.getFullYear() ? undefined : 'numeric'
	});
}

export const ext = (name) => (name.includes('.') ? name.split('.').pop().toLowerCase() : '');

const CODE = new Set(
	'js mjs cjs ts tsx jsx json jsonc yaml yml toml ini conf cfg xml html htm css scss sass less rs go py rb php java kt kts swift c h cpp hpp cc cs sh bash zsh fish ps1 sql lua dart r pl vue svelte dockerfile makefile gradle env log txt csv tsv gitignore'.split(' ')
);

/** Which viewer handles a file: image | video | audio | pdf | docx | sheet | pptx | markdown | text | office | none */
export function viewerKind(item, office) {
	const e = ext(item.name);
	const m = item.mime || '';
	if (m.startsWith('image/') && e !== 'svg' && e !== 'tif' && e !== 'tiff') return 'image';
	if (e === 'svg') return 'image';
	if (m.startsWith('video/')) return 'video';
	if (m.startsWith('audio/')) return 'audio';
	if (e === 'pdf') return 'pdf';
	if (e === 'pptx' || e === 'ppt' || e === 'odp') {
		return office?.extensions?.[e] ? 'office' : e === 'pptx' ? 'pptx' : 'none';
	}
	if (e === 'docx') return 'docx';
	if (['xlsx', 'xls', 'ods', 'csv', 'tsv', 'xlsm', 'xlsb'].includes(e)) return 'sheet';
	if (e === 'md' || e === 'markdown') return 'markdown';
	if (m.startsWith('text/') || CODE.has(e)) return 'text';
	if (office?.extensions?.[e]) return 'office';
	return 'none';
}

export const canEditInOffice = (item, office) =>
	!item.is_dir && !!office?.extensions?.[ext(item.name)]?.includes('edit');
