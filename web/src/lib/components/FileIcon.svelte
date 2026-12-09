<script>
	import {
		Folder,
		HardDrive,
		FileText,
		FileImage,
		FileVideo,
		FileAudio,
		FileSpreadsheet,
		Presentation,
		FileCode,
		FileArchive,
		File
	} from '@lucide/svelte';
	import { ext } from '#lib/format.js';

	let { item, size = 20 } = $props();

	const kinds = {
		folder: [Folder, '#5f6368'],
		mount: [HardDrive, '#5f6368'],
		image: [FileImage, '#d93025'],
		video: [FileVideo, '#d93025'],
		audio: [FileAudio, '#9334e6'],
		pdf: [FileText, '#d93025'],
		doc: [FileText, '#1a73e8'],
		sheet: [FileSpreadsheet, '#188038'],
		slides: [Presentation, '#f9ab00'],
		code: [FileCode, '#5f6368'],
		archive: [FileArchive, '#5f6368'],
		file: [File, '#5f6368']
	};

	function kind(item) {
		if (item.mount) return 'mount';
		if (item.is_dir) return 'folder';
		const e = ext(item.name);
		const m = item.mime || '';
		if (m.startsWith('image/')) return 'image';
		if (m.startsWith('video/')) return 'video';
		if (m.startsWith('audio/')) return 'audio';
		if (e === 'pdf') return 'pdf';
		if (['doc', 'docx', 'odt', 'rtf', 'txt', 'md'].includes(e)) return 'doc';
		if (['xls', 'xlsx', 'ods', 'csv', 'tsv'].includes(e)) return 'sheet';
		if (['ppt', 'pptx', 'odp', 'key'].includes(e)) return 'slides';
		if (['zip', 'rar', '7z', 'tar', 'gz', 'bz2', 'xz'].includes(e)) return 'archive';
		if (['js', 'ts', 'rs', 'go', 'py', 'json', 'html', 'css', 'sh', 'yml', 'yaml', 'toml', 'xml'].includes(e)) return 'code';
		return 'file';
	}

	const [Icon, color] = $derived(kinds[kind(item)]);
</script>

<Icon {size} {color} fill={item.is_dir ? color : 'none'} fill-opacity={item.is_dir ? 0.25 : 0} aria-hidden="true" />
