-- Bytes the worker served (streams, transcodes, artwork, downloads), rolled up by hour.
-- Counted in memory and flushed every half minute; rows older than 90 days are dropped.
-- The nil UUID stands for "nobody signed in" (artwork) and "no library".
CREATE TABLE traffic_hourly (
    bucket TIMESTAMPTZ NOT NULL,
    user_id UUID NOT NULL,
    library_id UUID NOT NULL,
    kind TEXT NOT NULL,
    via_relay BOOLEAN NOT NULL,
    bytes BIGINT NOT NULL DEFAULT 0,
    requests BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (bucket, user_id, library_id, kind, via_relay)
);
CREATE INDEX traffic_hourly_bucket_idx ON traffic_hourly (bucket);

-- The dashboard's activity feed reads every user's latest plays.
CREATE INDEX play_history_started_idx ON play_history (started_at DESC);
