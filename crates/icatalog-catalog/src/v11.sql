-- Expand category IDs without recording copies as user edits.
ALTER TABLE annotation RENAME TO annotation_v10;
CREATE TABLE annotation (
  asset_id INTEGER PRIMARY KEY REFERENCES asset(id) ON DELETE CASCADE,
  rating INTEGER NOT NULL DEFAULT 0 CHECK (rating >= 0 AND rating <= 5),
  label INTEGER NOT NULL DEFAULT 0 CHECK (label >= 0 AND label <= 10),
  caption TEXT,
  headline TEXT,
  creator TEXT,
  copyright TEXT,
  updated_utc TEXT
);
INSERT INTO annotation (asset_id,rating,label,caption,headline,creator,copyright,updated_utc)
  SELECT asset_id,rating,label,caption,headline,creator,copyright,updated_utc FROM annotation_v10;
DROP TABLE annotation_v10;
CREATE INDEX idx_annotation_rating ON annotation(rating);
CREATE INDEX idx_annotation_label ON annotation(label);
CREATE TRIGGER annotation_revision_insert AFTER INSERT ON annotation BEGIN
  UPDATE sync_revision SET revision=revision+1 WHERE kind='asset' AND entity_id=NEW.asset_id;
END;
CREATE TRIGGER annotation_revision_update AFTER UPDATE ON annotation
WHEN NEW.rating IS NOT OLD.rating OR NEW.label IS NOT OLD.label BEGIN
  UPDATE sync_revision SET revision=revision+1 WHERE kind='asset' AND entity_id=NEW.asset_id;
END;
CREATE TRIGGER annotation_revision_delete AFTER DELETE ON annotation BEGIN
  UPDATE sync_revision SET revision=revision+1 WHERE kind='asset' AND entity_id=OLD.asset_id;
END;
CREATE TRIGGER annotation_generation_insert AFTER INSERT ON annotation BEGIN
  UPDATE catalogue SET generation=generation+1;
END;
CREATE TRIGGER annotation_generation_update AFTER UPDATE ON annotation BEGIN
  UPDATE catalogue SET generation=generation+1;
END;
CREATE TRIGGER annotation_generation_delete AFTER DELETE ON annotation BEGIN
  UPDATE catalogue SET generation=generation+1;
END;
CREATE TRIGGER replica_annotation_text BEFORE UPDATE ON annotation
WHEN EXISTS(SELECT 1 FROM replica_base) AND
(NEW.caption IS NOT OLD.caption OR NEW.headline IS NOT OLD.headline OR NEW.creator IS NOT OLD.creator OR NEW.copyright IS NOT OLD.copyright)
BEGIN SELECT RAISE(ABORT,'only ratings, categories and keywords can be edited on a replica'); END;
CREATE TRIGGER replica_annotation_insert_text BEFORE INSERT ON annotation
WHEN EXISTS(SELECT 1 FROM replica_base) AND
(NEW.caption IS NOT NULL OR NEW.headline IS NOT NULL OR NEW.creator IS NOT NULL OR NEW.copyright IS NOT NULL)
BEGIN SELECT RAISE(ABORT,'only ratings, categories and keywords can be edited on a replica'); END;
CREATE TRIGGER replica_annotation_delete_text BEFORE DELETE ON annotation
WHEN EXISTS(SELECT 1 FROM replica_base) AND
(OLD.caption IS NOT NULL OR OLD.headline IS NOT NULL OR OLD.creator IS NOT NULL OR OLD.copyright IS NOT NULL)
BEGIN SELECT RAISE(ABORT,'server annotation text cannot be deleted on a replica'); END;

ALTER TABLE smart_rule_node RENAME TO smart_rule_node_v10;
CREATE TABLE smart_rule_node (
  collection_id INTEGER NOT NULL REFERENCES smart_collection(collection_id) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL CHECK(typeof(ordinal)='integer' AND ordinal BETWEEN 0 AND 127),
  parent INTEGER CHECK(parent IS NULL OR (typeof(parent)='integer' AND parent>=0 AND parent<ordinal)),
  kind INTEGER NOT NULL CHECK(typeof(kind)='integer' AND kind BETWEEN 0 AND 2),
  field TEXT,
  text_value TEXT,
  int_value INTEGER,
  PRIMARY KEY(collection_id,ordinal),
  CHECK((ordinal=0 AND parent IS NULL AND kind IN(0,1)) OR (ordinal>0 AND parent IS NOT NULL)),
  CHECK((kind IN(0,1) AND field IS NULL AND text_value IS NULL AND int_value IS NULL) OR
        (kind=2 AND field IS NOT NULL AND (
          (field IN('format','captured-from','captured-to','camera','lens','keyword','text')
             AND typeof(text_value)='text' AND length(CAST(text_value AS BLOB)) BETWEEN 1 AND 1024 AND int_value IS NULL) OR
          (field IN('min-rating','max-rating','label') AND text_value IS NULL AND typeof(int_value)='integer'
             AND int_value BETWEEN 0 AND CASE WHEN field='label' THEN 10 ELSE 5 END)
        )))
);
INSERT INTO smart_rule_node (collection_id,ordinal,parent,kind,field,text_value,int_value)
  SELECT collection_id,ordinal,parent,kind,field,text_value,int_value FROM smart_rule_node_v10;
DROP TABLE smart_rule_node_v10;
CREATE TRIGGER smart_rule_node_insert AFTER INSERT ON smart_rule_node BEGIN
  UPDATE sync_revision SET revision=revision+1 WHERE kind='collection' AND entity_id=NEW.collection_id;
  UPDATE catalogue SET generation=generation+1;
END;
CREATE TRIGGER smart_rule_node_update AFTER UPDATE ON smart_rule_node BEGIN
  UPDATE sync_revision SET revision=revision+1 WHERE kind='collection' AND entity_id=NEW.collection_id;
  UPDATE catalogue SET generation=generation+1;
  UPDATE sync_revision SET revision=revision+1 WHERE kind='collection' AND entity_id=OLD.collection_id AND OLD.collection_id!=NEW.collection_id;
END;
CREATE TRIGGER smart_rule_node_delete AFTER DELETE ON smart_rule_node BEGIN
  UPDATE sync_revision SET revision=revision+1 WHERE kind='collection' AND entity_id=OLD.collection_id;
  UPDATE catalogue SET generation=generation+1;
END;
UPDATE catalogue SET schema_version=11;
