-- Open tasks that have a due date, with what was last notified for each.
SELECT
    t.id     ,
    t.uuid   ,
    t.title  ,
    t.done   ,
    t.due    ,
    t.created,
    t.updated,
    t.remind ,
    t.nag    ,
    t.dirty  ,
    n.due    ,
    n.last
FROM
    task t
    LEFT JOIN notified n ON n.uuid = t.uuid
WHERE
    t.done = 0
    AND t.deleted = 0
    AND t.due IS NOT NULL
ORDER BY
    t.due
;
