import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	plugins: [
		sveltekit({
			// SPA mode: the Rust server serves index.html for every non-asset path.
			adapter: adapter({ fallback: 'index.html' })
		})
	],
	// `npm run dev` proxies API calls to the Rust server.
	server: { proxy: { '/api': 'http://localhost:8080' } }
});
