-- Version 3: what this device has notified about, per task. Only used by
-- frontends that show their own notifications (the Android app). Not
-- synced; mirrors the server's table of the same name.
CREATE TABLE notified (
    uuid    TEXT                PRIMARY KEY       ,
    due     INTEGER             NOT NULL          , -- due time notified for
    last    INTEGER             NOT NULL            -- unix seconds
);
