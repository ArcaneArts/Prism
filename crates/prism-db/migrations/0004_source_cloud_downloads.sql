-- Per-source switch: download cloud-only files (iCloud Drive and similar) for analysis.
-- Off, such files are identified from their names only and never downloaded.
ALTER TABLE sources ADD COLUMN cloud_download_enabled BOOLEAN NOT NULL DEFAULT TRUE;
