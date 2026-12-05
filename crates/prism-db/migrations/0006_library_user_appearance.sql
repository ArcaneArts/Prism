-- A library can carry a picture and a color, and so can a user (their profile picture). The
-- library and user pages tint the window from the color, or else from the picture.
ALTER TABLE libraries
    ADD COLUMN image_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    ADD COLUMN color TEXT;

ALTER TABLE users
    ADD COLUMN avatar_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    ADD COLUMN color TEXT;
