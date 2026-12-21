ALTER TABLE sessions
    DROP CONSTRAINT sessions_active_profile_id_fkey,
    ADD CONSTRAINT sessions_active_profile_id_fkey
        FOREIGN KEY (active_profile_id) REFERENCES user_profiles(id) ON DELETE NO ACTION;

ALTER TABLE device_codes
    DROP CONSTRAINT device_codes_approved_profile_id_fkey,
    ADD CONSTRAINT device_codes_approved_profile_id_fkey
        FOREIGN KEY (approved_profile_id) REFERENCES user_profiles(id) ON DELETE CASCADE;
