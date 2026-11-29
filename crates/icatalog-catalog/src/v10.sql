-- Collection deletions from replicas use a retained server tombstone to
-- distinguish a lost reply from an unrelated missing or recreated UID.
CREATE TABLE collection_tombstone (
  uid TEXT PRIMARY KEY NOT NULL CHECK(length(CAST(uid AS BLOB)) BETWEEN 1 AND 1024),
  revision INTEGER NOT NULL CHECK(typeof(revision)='integer' AND revision>=0)
);
DROP TRIGGER collection_sync_delete;
CREATE TRIGGER collection_tombstone_insert BEFORE DELETE ON collection BEGIN
  SELECT RAISE(ABORT,'collection revision is missing; deletion refused')
    WHERE NOT EXISTS(SELECT 1 FROM sync_revision
      WHERE kind='collection' AND entity_id=OLD.id);
  INSERT INTO collection_tombstone(uid,revision)
    SELECT OLD.uid,revision FROM sync_revision
    WHERE kind='collection' AND entity_id=OLD.id;
END;
CREATE TRIGGER collection_sync_delete AFTER DELETE ON collection BEGIN
  DELETE FROM sync_revision WHERE kind='collection' AND entity_id=OLD.id;
END;
CREATE TRIGGER collection_uid_no_reuse BEFORE INSERT ON collection
WHEN NEW.uid IS NOT NULL AND EXISTS(SELECT 1 FROM collection_tombstone WHERE uid=NEW.uid)
BEGIN SELECT RAISE(ABORT,'deleted collection uid cannot be reused'); END;
CREATE TRIGGER collection_uid_update_no_reuse BEFORE UPDATE OF uid ON collection
WHEN NEW.uid IS NOT NULL AND EXISTS(SELECT 1 FROM collection_tombstone WHERE uid=NEW.uid)
BEGIN SELECT RAISE(ABORT,'deleted collection uid cannot be reused'); END;
DROP TRIGGER replica_collection_delete;
UPDATE catalogue SET schema_version=10;
