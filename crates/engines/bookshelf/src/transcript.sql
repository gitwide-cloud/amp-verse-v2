BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS transcript(
    book TEXT NOT NULL,
    start REAL NOT NULL,
    end REAL NOT NULL,
    text TEXT NOT NULL,
    words TEXT,
    PRIMARY KEY(book,start)
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS transcript_remove AFTER DELETE ON books BEGIN
    DELETE FROM transcript WHERE book=OLD.id;
END;
PRAGMA user_version=2;
COMMIT;
