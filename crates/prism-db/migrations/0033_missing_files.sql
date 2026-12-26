-- Titles whose files a scan no longer finds. Lists leave them out, but nothing is deleted: when a
-- file returns, its title comes back with its progress and its place in playlists.
CREATE TABLE missing_items (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE
);
CREATE INDEX source_objects_missing_idx ON source_objects (source_id) WHERE is_missing;

-- A file that is gone can't be played, like one on storage that left the library.
CREATE OR REPLACE VIEW attached_media_files AS
SELECT mf.id, mf.item_id, mi.library_id, mf.source_object_id, so.source_id,
       so.relative_path, so.storage_key, so.filename, so.size_bytes, so.ciphertext_size_bytes,
       so.is_missing, (s.driver_kind = 's3' AND s.encrypt_s3) AS is_encrypted_s3,
       mf.role, mf.version_label, mf.part_index, mf.container, mf.video_codec, mf.audio_codec,
       mf.width, mf.height, mf.hdr_format, mf.bitrate_bps, mf.language, mf.is_default,
       mf.is_forced, mf.is_sdh, mf.probe_data, mf.created_at, mf.channels
FROM media_files mf
JOIN media_items mi ON mi.id = mf.item_id
JOIN source_objects so ON so.id = mf.source_object_id AND NOT so.is_missing
JOIN sources s ON s.id = so.source_id
JOIN library_sources ls ON ls.library_id = mi.library_id AND ls.source_id = so.source_id;

-- A title is back as soon as it has a file again, and so are its season and show, or its album.
CREATE FUNCTION prism_items_present(items UUID[]) RETURNS VOID LANGUAGE sql AS $$
    WITH RECURSIVE present AS (
        SELECT id, parent_id FROM media_items WHERE id = ANY(items)
        UNION
        SELECT parent.id, parent.parent_id FROM media_items parent JOIN present ON parent.id = present.parent_id
    )
    DELETE FROM missing_items WHERE item_id IN (SELECT id FROM present)
$$;

CREATE FUNCTION prism_object_returned() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    PERFORM prism_items_present(ARRAY(SELECT item_id FROM media_files WHERE source_object_id = NEW.id));
    RETURN NULL;
END $$;
CREATE TRIGGER source_object_returned AFTER UPDATE OF is_missing ON source_objects
    FOR EACH ROW WHEN (OLD.is_missing AND NOT NEW.is_missing) EXECUTE FUNCTION prism_object_returned();

CREATE FUNCTION prism_file_filed() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM missing_items) AND EXISTS (
        SELECT 1 FROM source_objects WHERE id = NEW.source_object_id AND NOT is_missing
    ) THEN
        PERFORM prism_items_present(ARRAY[NEW.item_id]);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER media_file_filed AFTER INSERT OR UPDATE OF item_id, source_object_id ON media_files
    FOR EACH ROW EXECUTE FUNCTION prism_file_filed();

-- A new episode can join a season that had none left.
CREATE FUNCTION prism_item_moved() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM missing_items)
        AND NOT EXISTS (SELECT 1 FROM missing_items WHERE item_id = NEW.id) THEN
        PERFORM prism_items_present(ARRAY[NEW.parent_id]);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER media_item_moved AFTER INSERT OR UPDATE OF parent_id ON media_items
    FOR EACH ROW WHEN (NEW.parent_id IS NOT NULL) EXECUTE FUNCTION prism_item_moved();
