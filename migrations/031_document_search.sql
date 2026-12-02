-- Keep the searchable representation separate from editor JSON. Plain SQLite
-- triggers cover every writer, including restores, copies and legacy imports.
CREATE TABLE IF NOT EXISTS document_search_text (
    id INTEGER PRIMARY KEY,
    document_id TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS document_search_fts USING fts5(
    name, body, content='document_search_text', content_rowid='id', tokenize='trigram'
);

CREATE VIEW IF NOT EXISTS document_search_source AS
SELECT d.id AS document_id, f.name,
    COALESCE((
        SELECT group_concat(fragment, char(10) ORDER BY first_node) FROM (
            SELECT min(j.id) AS first_node,
                group_concat(CASE j.type WHEN 'true' THEN 'true' WHEN 'false' THEN 'false'
                             ELSE CAST(j.atom AS TEXT) END, '' ORDER BY j.id) AS fragment
            FROM json_tree(CASE WHEN json_valid(d.content) THEN d.content ELSE 'null' END) j
            WHERE j.atom IS NOT NULL AND (
                j.fullkey IN ('$', '$.text', '$.body', '$.title')
                OR (d.doc_type = 'writer' AND (j.fullkey LIKE '$.body[%' OR j.fullkey LIKE '$.blocks[%')
                    AND j.key IN ('text', 'code', 'alt_text'))
                OR (d.doc_type = 'writer' AND j.fullkey IN ('$.professional.header', '$.professional.footer'))
                OR (d.doc_type IN ('slides', 'presentation') AND j.fullkey LIKE '$.slides[%'
                    AND j.key IN ('text', 'notes', 'alt_text', 'title'))
                OR (d.doc_type = 'whiteboard' AND j.fullkey LIKE '$.layers[%'
                    AND j.key = 'text')
                OR (d.doc_type = 'calc' AND j.fullkey LIKE '$.sheets[%'
                    AND (j.fullkey LIKE '%.cells%.value.value' OR j.key = 'name'))
            )
            GROUP BY CASE
                -- Adjacent formatting runs paint a single continuous word.
                WHEN j.key = 'text' AND (j.path LIKE '%.runs[%' OR j.path LIKE '%.content[%'
                                           OR j.path LIKE '%.text[%')
                THEN rtrim(rtrim(j.path, '0123456789]'), '[')
                ELSE j.fullkey END
        )
    ), '') AS body
FROM documents d JOIN files f ON f.id = d.file_id;

CREATE TRIGGER IF NOT EXISTS search_index_insert AFTER INSERT ON document_search_text BEGIN
    INSERT INTO document_search_fts(rowid, name, body) VALUES (NEW.id, NEW.name, NEW.body);
END;
CREATE TRIGGER IF NOT EXISTS search_index_update AFTER UPDATE ON document_search_text BEGIN
    INSERT INTO document_search_fts(document_search_fts, rowid, name, body)
        VALUES ('delete', OLD.id, OLD.name, OLD.body);
    INSERT INTO document_search_fts(rowid, name, body) VALUES (NEW.id, NEW.name, NEW.body);
END;
CREATE TRIGGER IF NOT EXISTS search_index_delete AFTER DELETE ON document_search_text BEGIN
    INSERT INTO document_search_fts(document_search_fts, rowid, name, body)
        VALUES ('delete', OLD.id, OLD.name, OLD.body);
END;
CREATE TRIGGER IF NOT EXISTS search_document_insert AFTER INSERT ON documents BEGIN
    INSERT INTO document_search_text(document_id, name, body)
        SELECT document_id, name, body FROM document_search_source WHERE document_id = NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS search_document_update AFTER UPDATE OF content, doc_type, file_id ON documents BEGIN
    UPDATE document_search_text SET (name, body) =
        (SELECT name, body FROM document_search_source WHERE document_id = NEW.id)
        WHERE document_id = NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS search_document_delete AFTER DELETE ON documents BEGIN
    DELETE FROM document_search_text WHERE document_id = OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS search_file_rename AFTER UPDATE OF name ON files WHEN OLD.name <> NEW.name BEGIN
    UPDATE document_search_text SET name = NEW.name WHERE document_id IN
        (SELECT id FROM documents WHERE file_id = NEW.id);
END;
-- Existing installations are backfilled exactly once, inside the migration.
INSERT INTO document_search_text(document_id, name, body)
SELECT source.document_id, source.name, source.body FROM document_search_source source
WHERE NOT EXISTS (SELECT 1 FROM document_search_text t WHERE t.document_id = source.document_id);
