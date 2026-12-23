-- Legacy shelves had no recorded profile. Keep their IDs and membership on main.
ALTER TABLE bookshelves
    ADD COLUMN profile_id UUID REFERENCES user_profiles(id) ON DELETE CASCADE,
    ADD COLUMN profile_key UUID GENERATED ALWAYS AS (COALESCE(profile_id, user_id)) STORED;
DROP INDEX bookshelves_user_name_idx;
CREATE UNIQUE INDEX bookshelves_profile_name_idx ON bookshelves (user_id, profile_key, LOWER(name));
CREATE INDEX bookshelves_profile_idx ON bookshelves (profile_id) WHERE profile_id IS NOT NULL;
