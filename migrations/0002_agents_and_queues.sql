CREATE TYPE task_priority AS ENUM ('low', 'medium', 'high');

CREATE TABLE agents (
    id            BIGSERIAL PRIMARY KEY,
    email         TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE tasks
    ADD COLUMN description TEXT NOT NULL DEFAULT '',
    ADD COLUMN image_url TEXT,
    ADD COLUMN priority task_priority NOT NULL DEFAULT 'medium',
    ADD COLUMN assigned_agent_id BIGINT REFERENCES agents(id) ON DELETE SET NULL,
    ADD COLUMN assigned_at TIMESTAMPTZ;

CREATE INDEX idx_tasks_assignment ON tasks(done, assigned_agent_id, priority, created_at);

CREATE TABLE agent_refresh_tokens (
    token      TEXT PRIMARY KEY,
    agent_id   BIGINT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE tags (
    id         BIGSERIAL PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE tag_attributes (
    tag_id      BIGINT PRIMARY KEY REFERENCES tags(id) ON DELETE CASCADE,
    title       TEXT,
    description TEXT,
    image_url   TEXT,
    priority    task_priority
);

CREATE TABLE queues (
    id         BIGSERIAL PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE task_tags (
    task_id BIGINT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    tag_id  BIGINT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, tag_id)
);
CREATE INDEX idx_task_tags_tag ON task_tags(tag_id, task_id);

CREATE TABLE queue_tags (
    queue_id BIGINT NOT NULL REFERENCES queues(id) ON DELETE CASCADE,
    tag_id   BIGINT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (queue_id, tag_id)
);
CREATE INDEX idx_queue_tags_tag ON queue_tags(tag_id, queue_id);

CREATE TABLE task_queues (
    task_id  BIGINT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    queue_id BIGINT NOT NULL REFERENCES queues(id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, queue_id)
);
CREATE INDEX idx_task_queues_queue ON task_queues(queue_id, task_id);

CREATE TABLE queue_agents (
    queue_id BIGINT NOT NULL REFERENCES queues(id) ON DELETE CASCADE,
    agent_id BIGINT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    PRIMARY KEY (queue_id, agent_id)
);
CREATE INDEX idx_queue_agents_agent ON queue_agents(agent_id, queue_id);
