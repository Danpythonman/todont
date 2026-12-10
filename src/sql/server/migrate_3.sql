-- Version 3: UnifiedPush endpoints of devices that want a "sync now" push
-- when another device changes something. Not synced.
CREATE TABLE push (
    endpoint TEXT               PRIMARY KEY       ,
    seen     INTEGER            NOT NULL            -- unix seconds, last sync
);
