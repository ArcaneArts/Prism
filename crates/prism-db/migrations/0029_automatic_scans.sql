-- Nothing read this setting before, and the app always saved buckets with it off.
UPDATE sources SET watch_enabled = TRUE WHERE driver_kind = 's3';
