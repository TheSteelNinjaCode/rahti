BEGIN READ ONLY;
SET LOCAL search_path = pg_catalog;
SET LOCAL statement_timeout = '10s';
SELECT json_build_object('tables', COALESCE(json_agg(json_build_object(
    'name', t.relname,
    'columns', (
        SELECT json_agg(json_build_object(
            'name', a.attname, 'type', format_type(a.atttypid, a.atttypmod),
            'required', a.attnotnull,
            'pk', CASE WHEN EXISTS (
                SELECT FROM pg_index i WHERE i.indrelid = t.oid AND i.indisprimary
                AND a.attnum IN (SELECT k FROM unnest(i.indkey) WITH ORDINALITY AS keys(k, n)
                                 WHERE n <= i.indnkeyatts)
            ) THEN 1 ELSE 0 END
        ) ORDER BY a.attnum)
        FROM pg_attribute a
        WHERE a.attrelid = t.oid AND a.attnum > 0 AND NOT a.attisdropped
    ),
    'indexes', COALESCE((
        SELECT json_agg(json_build_object(
            'name', idx.relname, 'unique', i.indisunique, 'partial', i.indpred IS NOT NULL,
            'columns', (
                SELECT json_agg(a.attname ORDER BY n)
                FROM unnest(i.indkey) WITH ORDINALITY AS keys(k, n)
                LEFT JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k
                WHERE n <= i.indnkeyatts
            )
        ) ORDER BY idx.relname)
        FROM pg_index i JOIN pg_class idx ON idx.oid = i.indexrelid
        WHERE i.indrelid = t.oid AND i.indisvalid AND i.indisready
    ), '[]'::json)
) ORDER BY t.relname), '[]'::json))
FROM pg_class t JOIN pg_namespace ns ON ns.oid = t.relnamespace
WHERE ns.nspname = 'public' AND t.relkind IN ('r', 'p')
  AND NOT t.relispartition AND t.relname <> 'seaql_migrations';
COMMIT;
