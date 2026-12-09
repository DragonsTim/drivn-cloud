# Drivn

A lightweight, self-hosted cloud drive. One Docker container, Google Drive-like web app, built-in document viewers.

> **Status:** early development. Usable for testing; expect breaking changes before 1.0.

## Features

- **Drive-style web app:** list and grid view, sorting, breadcrumbs, multi-select, context menu, drag & drop, keyboard shortcuts, dark mode
- **Files:** folders, rename, move (also by dragging onto a folder), trash with restore, search by name, download folders and selections as ZIP
- **Uploads:** drag & drop files and whole folders; large files upload in chunks and resume after a dropped connection
- **Built-in viewers:** PDF, DOCX, XLSX/CSV, PPTX (basic), images, video, audio, Markdown and code, all rendered in the browser; thumbnails for images and PDFs
- **Sharing:** links with optional password and expiry; share with other users as viewer or editor
- **Users:** first-run admin setup, admin user management, change password
- **Server folders:** show folders from the server (e.g. `/mnt/media`) in the drive with `DRIVN_MOUNTS`; browse, upload, rename, move, trash, share, ZIP and edit work on the real files, optionally read-only
- **Optional office editing:** Collabora Online or ONLYOFFICE via WOPI, as a separate container; create new documents, spreadsheets and presentations from the New menu
- **Light:** a single 8.5 MB binary; about 25 MB RAM idle, about 35 MB while streaming a 200 MB upload and download

## Quick start

```bash
git clone https://github.com/DragonsTim/drivn-cloud.git
cd drivn-cloud
docker compose up -d --build
```

Open http://localhost:8080 and create the admin account. Your data lives in `./data`; back up that directory.

## Office editing (optional)

Drivn stays small without it. To edit DOCX/XLSX/PPTX in the browser, start an office server next to it:

```bash
cp .env.example .env   # then uncomment the office settings
# Collabora needs a WOPI proof key, created once:
mkdir -p data/collabora && openssl genrsa -traditional -out data/collabora/proof_key 2048
sudo chown 1001 data/collabora/proof_key && sudo chmod 400 data/collabora/proof_key
docker compose --profile collabora up -d    # ~1 GB RAM
# or
docker compose --profile onlyoffice up -d   # best DOCX fidelity, ~4 GB RAM
```

With the office module enabled, documents get an **Open in editor** button and presentations get a full-fidelity preview.

Security: every request from the office server must carry a valid WOPI proof signature (RSA keys from the office server's discovery) in addition to a per-user, per-file access token, so a leaked token alone can't read or overwrite files. Office servers that publish no proof keys are refused. For an office server on another host, use `https://` in `DRIVN_OFFICE_URL`; certificates are verified against the system CA bundle shipped in the image. Both setups are tested end to end in CI against real Collabora and ONLYOFFICE.

## Configuration

Server folders: mount the host folder into the container and name it in `DRIVN_MOUNTS`:

```yaml
# docker-compose.yml, service drivn
    volumes:
      - ./data:/data
      - /mnt/media:/mnt/media
    environment:
      DRIVN_MOUNTS: Media=/mnt/media
```

The folder appears in the first admin's drive and can be shared like any other. Changes made directly on the server show up when a folder is opened (and in an hourly full scan). Items trashed in Drivn are kept in `.drivn-trash` inside the server folder until deleted for good.

All settings are environment variables (see [.env.example](.env.example)).

| Variable | Default | Description |
|---|---|---|
| `DRIVN_ADDR` | `0.0.0.0:8080` | Address the server listens on |
| `DRIVN_DATA_DIR` | `./data` (`/data` in Docker) | Database and files; back up this directory |
| `DRIVN_PUBLIC_URL` | – | Public URL; `https://` enables secure cookies |
| `DRIVN_ADMIN_USER`, `DRIVN_ADMIN_PASSWORD` | – | Create the first admin on startup instead of in the browser |
| `DRIVN_MAX_UPLOAD_MB` | unlimited | Maximum upload size |
| `DRIVN_MOUNTS` | – | Server folders shown in the drive, e.g. `Media=/mnt/media,Backups=/mnt/backups:ro` |
| `DRIVN_OFFICE_URL` | – | Office server as reachable from Drivn; enables office editing |
| `DRIVN_OFFICE_PUBLIC_URL` | `DRIVN_OFFICE_URL` | Office server as reachable from browsers |
| `DRIVN_WOPI_BASE_URL` | `DRIVN_PUBLIC_URL` | Drivn as reachable from the office server |

Behind a reverse proxy, set `DRIVN_PUBLIC_URL` and allow large request bodies (uploads are sent in 8 MB chunks).

## Tech stack

- **Backend:** Rust ([axum](https://github.com/tokio-rs/axum) on tokio), SQLite via sqlx
- **Frontend:** SvelteKit (Svelte 5), built as a static SPA and embedded in the binary
- **Storage:** file contents on the local filesystem, metadata in SQLite
- **Delivery:** a single static binary in a `scratch` Docker image (amd64 and arm64)

## Development

Requires Rust (stable) and Node.js.

```bash
cd web && npm install && npm run build && cd ..   # build the SPA (embedded at compile time)
cargo run                                         # http://localhost:8080
cargo test
```

For frontend work, run `npm run dev` in `web/` alongside `cargo run`; Vite proxies `/api` to the Rust server.

## Roadmap

1. ~~**Core MVP:** login, users, upload/download, folders, rename/move/delete, trash, search, Docker image~~
2. ~~**Preview & sharing:** in-browser viewers, share links (password, expiry), thumbnails~~
3. ~~**Office module:** WOPI integration with Collabora or ONLYOFFICE, better PPTX preview~~
4. **Later:** WebDAV, sync clients, S3 storage, versioning

## License

Drivn is licensed under the [GNU Affero General Public License v3.0](LICENSE).
