-- D240. One derived SigLIP 2 vector per asset. Check the source and
-- preview hashes on read so replacing a preview can leave a stale row.
CREATE TABLE image_embedding (
  asset_id INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
  asset_uid TEXT NOT NULL CHECK(typeof(asset_uid)='text' AND length(CAST(asset_uid AS BLOB)) BETWEEN 1 AND 1024),
  source_hash TEXT NOT NULL CHECK(typeof(source_hash)='text' AND length(CAST(source_hash AS BLOB)) BETWEEN 1 AND 1024),
  preview_hash TEXT NOT NULL CHECK(typeof(preview_hash)='text' AND length(CAST(preview_hash AS BLOB))=64
    AND length(preview_hash)=64 AND preview_hash NOT GLOB '*[^0-9a-f]*'),
  model TEXT NOT NULL CHECK(typeof(model)='text' AND length(CAST(model AS BLOB)) BETWEEN 1 AND 256),
  embedding BLOB NOT NULL CHECK(typeof(embedding)='blob' AND length(embedding)=3072),
  checksum BLOB NOT NULL CHECK(typeof(checksum)='blob' AND length(checksum)=32)
);
CREATE TRIGGER image_embedding_generation_insert AFTER INSERT ON image_embedding BEGIN
  UPDATE catalogue SET generation=generation+1;
END;
CREATE TRIGGER image_embedding_generation_delete AFTER DELETE ON image_embedding BEGIN
  UPDATE catalogue SET generation=generation+1;
END;
CREATE TRIGGER image_embedding_generation_update AFTER UPDATE ON image_embedding
WHEN NEW.asset_id IS NOT OLD.asset_id OR NEW.asset_uid IS NOT OLD.asset_uid
  OR NEW.source_hash IS NOT OLD.source_hash OR NEW.preview_hash IS NOT OLD.preview_hash
  OR NEW.model IS NOT OLD.model OR NEW.embedding IS NOT OLD.embedding OR NEW.checksum IS NOT OLD.checksum
BEGIN
  UPDATE catalogue SET generation=generation+1;
END;
UPDATE catalogue SET schema_version=13;
