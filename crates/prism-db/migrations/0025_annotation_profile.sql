-- NULL means the main profile. Deleting a profile must never reassign its notes.
ALTER TABLE annotations
    DROP CONSTRAINT annotations_profile_id_fkey,
    ADD CONSTRAINT annotations_profile_id_fkey
        FOREIGN KEY (profile_id) REFERENCES user_profiles(id) ON DELETE CASCADE;
CREATE INDEX annotations_profile_idx ON annotations (profile_id) WHERE profile_id IS NOT NULL;
