CREATE OR REPLACE VIEW attached_media_files AS
SELECT mf.id, mf.item_id, mi.library_id, mf.source_object_id, so.source_id,
       so.relative_path, so.storage_key, so.filename, so.size_bytes, so.ciphertext_size_bytes,
       so.is_missing, (s.driver_kind = 's3' AND s.encrypt_s3) AS is_encrypted_s3,
       mf.role, mf.version_label, mf.part_index, mf.container, mf.video_codec, mf.audio_codec,
       mf.width, mf.height, mf.hdr_format, mf.bitrate_bps, mf.language, mf.is_default,
       mf.is_forced, mf.is_sdh, mf.probe_data, mf.created_at, mf.channels
FROM media_files mf
JOIN media_items mi ON mi.id = mf.item_id
JOIN source_objects so ON so.id = mf.source_object_id
JOIN sources s ON s.id = so.source_id
JOIN library_sources ls ON ls.library_id = mi.library_id AND ls.source_id = so.source_id;
