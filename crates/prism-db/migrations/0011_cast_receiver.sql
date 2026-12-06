-- Prism Phase 5, Cycle 1: a custom Cast receiver that decrypts PrismCrypt on the device.

-- The receiver app ID registered in the Google Cast console. NULL means the Default Media
-- Receiver (or the worker's PRISM_CAST_APP_ID environment variable, when set).
ALTER TABLE worker_config ADD COLUMN cast_receiver_app_id TEXT;

-- A link made for a custom receiver that may fetch the file straight from S3 and decrypt it on
-- the device (GET /api/v1/cast/direct/{token}). Default Media Receiver and AirPlay links never can.
ALTER TABLE cast_links ADD COLUMN direct BOOLEAN NOT NULL DEFAULT FALSE;
