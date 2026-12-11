CREATE TYPE agent_role AS ENUM ('agent', 'admin');
ALTER TABLE agents
    ADD COLUMN role agent_role NOT NULL DEFAULT 'agent';

CREATE TYPE tag_attribute_code AS ENUM ('priority', 'description', 'title');

ALTER TABLE tag_attributes RENAME TO legacy_tag_attributes;
ALTER INDEX tag_attributes_pkey RENAME TO legacy_tag_attributes_pkey;

CREATE TABLE tag_attributes (
    id     BIGSERIAL PRIMARY KEY,
    tag_id BIGINT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    code   tag_attribute_code NOT NULL,
    value  TEXT NOT NULL CHECK (value <> ''),
    CONSTRAINT tag_attributes_code_value_check
        CHECK (code <> 'priority' OR value IN ('low', 'medium', 'high')),
    UNIQUE (tag_id, code)
);

INSERT INTO tag_attributes (tag_id, code, value)
SELECT tag_id, 'title'::tag_attribute_code, title FROM legacy_tag_attributes WHERE title IS NOT NULL
UNION ALL
SELECT tag_id, 'description'::tag_attribute_code, description FROM legacy_tag_attributes WHERE description IS NOT NULL
UNION ALL
SELECT tag_id, 'priority'::tag_attribute_code, priority::TEXT FROM legacy_tag_attributes WHERE priority IS NOT NULL;

DROP TABLE legacy_tag_attributes;
