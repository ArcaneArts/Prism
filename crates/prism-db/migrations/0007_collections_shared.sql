-- Collections are shared with everyone on the server (each viewer still sees only the items in
-- libraries they can open). A collection can carry a picture that replaces its 2x2 cover and a
-- color for its page, like libraries.
ALTER TABLE collections
    ADD COLUMN image_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    ADD COLUMN color TEXT,
    -- `auto` collections are found by Prism (a numbered movie series); `auto_key` names the
    -- series so a rescan finds the same collection again.
    ADD COLUMN auto_key TEXT;

ALTER TABLE collections DROP CONSTRAINT IF EXISTS collections_kind_check;
ALTER TABLE collections ADD CONSTRAINT collections_kind_check CHECK (kind IN ('manual', 'tmdb', 'auto'));
CREATE UNIQUE INDEX collections_auto_key_idx ON collections (auto_key) WHERE auto_key IS NOT NULL;

-- Collections Prism made that someone deleted: `tmdb:<id>` or `auto:<key>`. They are not made
-- again by later scans.
CREATE TABLE dismissed_collections (
    key TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    dismissed_by UUID REFERENCES users(id) ON DELETE SET NULL,
    dismissed_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
