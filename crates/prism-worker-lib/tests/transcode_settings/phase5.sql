-- This runs against 0012. Keep the fixture independent of today's repository queries.
UPDATE worker_config SET transcode_settings =
    '{"hw_accel_preference":"software","max_concurrent_transcodes":1,
      "hls_segment_duration_secs":3,"temp_cache_max_mb":256}';

INSERT INTO user_profiles (id, user_id, name, is_kids, max_content_rating, allow_unrated)
    SELECT gen_random_uuid(), id, 'Kids', TRUE, 'PG', FALSE FROM users WHERE username = 'reader';
INSERT INTO libraries (id, name) VALUES (gen_random_uuid(), 'Shared'), (gen_random_uuid(), 'Private');
INSERT INTO user_library_permissions (user_id, library_id, access_level)
    SELECT u.id, l.id, 'read' FROM users u, libraries l WHERE u.username = 'reader' AND l.name = 'Shared';
INSERT INTO library_sources (library_id, source_id, allow_uploads)
    SELECT l.id, s.id, FALSE FROM libraries l, sources s WHERE l.name = 'Shared';

INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, metadata_locked,
                         title, sort_title, content_rating, duration_ms)
    SELECT gen_random_uuid(), id, 'movie', 'watch', 'manual', TRUE, 'My cut', 'My cut', 'R', 12000
    FROM libraries WHERE name = 'Shared';
INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, content_rating)
    SELECT gen_random_uuid(), id, 'ebook', 'read', 'matched', name, name, 'G' FROM libraries;
INSERT INTO ebook_details (item_id, format, page_count)
    SELECT id, 'pdf', 1 FROM media_items WHERE item_kind = 'ebook';
INSERT INTO media_files (id, item_id, source_object_id, container, video_codec, audio_codec, width, height, channels)
    SELECT gen_random_uuid(), m.id, o.id, 'mp4', 'mpeg4', 'aac', 160, 90, 1
    FROM media_items m, source_objects o WHERE m.item_kind = 'movie';

INSERT INTO playback_progress (user_id, item_id, position_ms, percent_complete, play_count, updated_at)
    SELECT u.id, m.id, 3000, 0.25, 2, '2025-02-01T00:00:00Z'
    FROM users u, media_items m WHERE u.username = 'reader' AND m.item_kind = 'movie';
INSERT INTO user_item_ratings (user_id, item_id, rating, favorite)
    SELECT user_id, item_id, 4, TRUE FROM playback_progress;
INSERT INTO user_item_prefs (user_id, item_id, playback_rate, skip_silence)
    SELECT user_id, item_id, 1.5, TRUE FROM playback_progress;

INSERT INTO bookshelves (id, user_id, name)
    SELECT gen_random_uuid(), id, 'Favorites' FROM users WHERE username = 'reader';
INSERT INTO bookshelf_items (bookshelf_id, item_id, position)
    SELECT b.id, m.id, 7 FROM bookshelves b, media_items m WHERE m.title = 'Shared';
INSERT INTO annotations (id, user_id, profile_id, item_id, kind, locator_type, page_number, note_markdown)
    SELECT gen_random_uuid(), b.user_id, p.id, i.item_id, 'note', 'pdf_page', 1,
           CASE WHEN p.id IS NULL THEN 'Main note' ELSE 'Kids note' END
    FROM bookshelves b JOIN bookshelf_items i ON i.bookshelf_id = b.id
    CROSS JOIN (SELECT id FROM user_profiles UNION ALL SELECT NULL::uuid) p;
