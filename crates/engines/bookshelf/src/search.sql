BEGIN IMMEDIATE;
CREATE VIRTUAL TABLE shelf_search USING fts5(
    text, book UNINDEXED, at UNINDEXED, kind UNINDEXED, tokenize='unicode61 remove_diacritics 2'
);
CREATE VIEW shelf_entries AS
    SELECT c.value ->> '$.title' AS text, b.id AS book, c.value ->> '$.start' AS at, 'chapter' AS kind
    FROM books b, json_each(CASE WHEN json_valid(b.data) THEN b.data END, '$.chapters') c WHERE c.type='object'
    UNION ALL
    SELECT n.value ->> '$.note', b.id, n.value ->> '$.at', 'note'
    FROM books b, json_each(CASE WHEN json_valid(b.data) THEN b.data END, '$.bookmarks') n
    WHERE CASE WHEN n.type='object' THEN length(n.value ->> '$.note') > 0 END;
INSERT INTO shelf_search SELECT * FROM shelf_entries;
CREATE TRIGGER shelf_add AFTER INSERT ON books BEGIN
    INSERT INTO shelf_search SELECT * FROM shelf_entries WHERE book=NEW.id;
END;
CREATE TRIGGER shelf_edit AFTER UPDATE OF data ON books
WHEN OLD.data -> '$.chapters' IS NOT NEW.data -> '$.chapters'
  OR OLD.data -> '$.bookmarks' IS NOT NEW.data -> '$.bookmarks'
BEGIN
    DELETE FROM shelf_search WHERE book=OLD.id AND kind IN ('note','chapter');
    INSERT INTO shelf_search SELECT * FROM shelf_entries WHERE book=NEW.id;
END;
CREATE TRIGGER shelf_remove AFTER DELETE ON books BEGIN
    DELETE FROM shelf_search WHERE book=OLD.id;
END;
PRAGMA user_version=1;
COMMIT;
