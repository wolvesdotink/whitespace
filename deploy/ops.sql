-- The login of ws-ops and its rights: those the staff check needs and no
-- other. bins/ws-ops/README.md says what a taken-over service can do with them.
-- Read by psql as postgres, from setup.sh, which sets the password and says with
-- `actions` whether ws-ops may reboot. Running it again converges.
SELECT to_regclass('staff.log') IS NULL OR to_regclass('ws_core.programs') IS NULL AS early \gset
\if :early
\warn 'ws-ops has no login or lacks a right: run setup.sh database again once the hub of this release has started'
\quit
\endif
BEGIN;
SELECT 'CREATE ROLE ws_ops' WHERE to_regrole('ws_ops') IS NULL \gexec
-- The service's pool of 10 (`WS_DATABASE_POOL_SIZE`) and a margin. The server
-- enforces it, also against a taken-over service.
ALTER ROLE ws_ops LOGIN CONNECTION LIMIT 12;
GRANT USAGE ON SCHEMA staff, ws_core TO ws_ops;
GRANT SELECT ON ws_core.schema_migrations, ws_core.programs TO ws_ops;
GRANT SELECT ON staff.members, staff.keys, staff.roles, staff.clock, staff.replay_records TO ws_ops;
GRANT UPDATE (value) ON staff.clock TO ws_ops;
GRANT INSERT, DELETE ON staff.replay_records TO ws_ops;
-- Accepting a request locks the key's row and shares its member's row,
-- which Postgres allows only with UPDATE on a column of each table.
GRANT UPDATE (enrolled_at) ON staff.keys, staff.members TO ws_ops;
\if :actions
-- The entry of a reboot. Writing one takes the log's lock in EXCLUSIVE
-- mode, which Postgres allows only with UPDATE, DELETE or TRUNCATE on the
-- whole table, not on a column; the log's triggers refuse all three.
GRANT SELECT, INSERT, UPDATE ON staff.log TO ws_ops;
\else
REVOKE ALL ON staff.log FROM ws_ops;
\endif
COMMIT;
