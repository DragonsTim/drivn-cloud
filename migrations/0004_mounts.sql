-- Server folders mounted into the drive (DRIVN_MOUNTS). For rows inside a mount, `disk_path` is
-- the absolute path of the file or folder on disk; NULL for normal items stored in data/files.
ALTER TABLE files ADD COLUMN disk_path TEXT;
-- 1 for the folder that represents a configured mount itself.
ALTER TABLE files ADD COLUMN mount INTEGER NOT NULL DEFAULT 0;
CREATE INDEX files_disk_path ON files (disk_path) WHERE disk_path IS NOT NULL;
-- Items inside a read-only mount (":ro"); refreshed from the config on every scan.
ALTER TABLE files ADD COLUMN read_only INTEGER NOT NULL DEFAULT 0;
