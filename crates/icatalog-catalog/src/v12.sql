-- D198. Only repair exact v7-generated identities that could never be
-- encoded in a sync baseline or a deletion tombstone. Entity keys are
-- scoped by catalogue ID. Keep the unique index and tombstone guard live.
DROP TRIGGER collection_uid_immutable;
UPDATE collection SET uid = icatalog_compact_legacy_uid(uid)
 WHERE length(CAST(uid AS BLOB)) > 1024
   AND uid = 'legacy:' || (SELECT id FROM catalogue LIMIT 1) || ':' || id;
CREATE TRIGGER collection_uid_immutable BEFORE UPDATE OF uid ON collection
WHEN OLD.uid IS NOT NULL AND NEW.uid IS NOT OLD.uid
BEGIN SELECT RAISE(ABORT,'collection uid is immutable'); END;
UPDATE catalogue SET schema_version=12;
