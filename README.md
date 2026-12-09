# Drivn

A lightweight, self-hosted cloud drive. One Docker container, Google Drive-like web app, built-in document viewers.

> **Status:** early planning. Nothing to install yet.

## Goals

- **Lightweight:** the core should run in under ~100 MB of RAM, even on a Raspberry Pi or a small VPS.
- **Simple setup:** one container, one `docker-compose.yml`, ready in minutes.
- **Great web app:** fast and modern, with drag & drop, keyboard shortcuts, dark mode and previews.
- **Built-in viewers:** PDF, DOCX, XLSX, PPTX, images, video, audio, Markdown and code, right in the browser.
- **Optional office editing:** Collabora or OnlyOffice via WOPI as a separate module, so the core stays small.

Desktop and mobile sync clients come later, once the web app is solid.

## Tech stack

- **Backend:** Rust ([axum](https://github.com/tokio-rs/axum) on tokio)
- **Database:** SQLite by default
- **Frontend:** SvelteKit, built as a static SPA and embedded in the binary
- **Delivery:** a single binary in a single Docker image (amd64 and arm64)

## Development

Requires Rust (stable) and Node.js.

```bash
cd web && npm install && npm run build && cd ..   # build the SPA (embedded at compile time)
cargo run                                         # http://localhost:8080
```

For frontend work, run `npm run dev` in `web/` alongside `cargo run`; Vite proxies `/api` to the Rust server.

With Docker: `docker compose up --build`.

### Configuration

| Variable | Default | Description |
|---|---|---|
| `DRIVN_ADDR` | `0.0.0.0:8080` | Address the server listens on |
| `DRIVN_DATA_DIR` | `./data` (`/data` in Docker) | Database and files; back up this directory |

## Roadmap

1. **Core MVP:** login, users, upload/download, folders, rename/move/delete, trash, search, Docker image
2. **Preview & sharing:** in-browser viewers, share links (password, expiry), thumbnails
3. **Office module:** WOPI integration with Collabora or OnlyOffice
4. **Later:** WebDAV, sync clients, S3 storage, versioning

## License

Drivn is licensed under the [GNU Affero General Public License v3.0](LICENSE).
