ALTER TABLE routing_groups ADD COLUMN strategy TEXT NOT NULL DEFAULT 'ordered'
    CHECK(strategy IN ('ordered','manual','rotate','weighted','quota'));
ALTER TABLE routing_groups ADD COLUMN prefer_previous INTEGER NOT NULL DEFAULT 1 CHECK(prefer_previous IN (0,1));
ALTER TABLE routing_groups ADD COLUMN manual_target TEXT;

ALTER TABLE routing_group_members RENAME TO old_routing_members;
CREATE TABLE routing_group_members (
    group_id TEXT NOT NULL REFERENCES routing_groups(id) ON DELETE CASCADE,
    builtin_model_id TEXT REFERENCES provider_models(id) ON DELETE RESTRICT,
    plugin_model_id TEXT,
    priority INTEGER NOT NULL CHECK(priority>=0),
    enabled INTEGER NOT NULL CHECK(enabled IN(0,1)),
    destination TEXT NOT NULL,
    weight INTEGER NOT NULL DEFAULT 1 CHECK(weight BETWEEN 1 AND 100),
    min_input INTEGER NOT NULL DEFAULT 0 CHECK(min_input>=0),
    prefer_images INTEGER NOT NULL DEFAULT 0 CHECK(prefer_images IN(0,1)),
    prefer_effort TEXT NOT NULL DEFAULT '',
    CHECK((builtin_model_id IS NULL) <> (plugin_model_id IS NULL)),
    CHECK(plugin_model_id IS NULL OR plugin_model_id LIKE 'plugin:%/%/%'),
    PRIMARY KEY(group_id,priority),
    UNIQUE(group_id,builtin_model_id),
    UNIQUE(group_id,plugin_model_id)
);
INSERT INTO routing_group_members(group_id,builtin_model_id,priority,enabled,destination)
SELECT group_id,model_id,priority,enabled,destination FROM old_routing_members;
DROP TABLE old_routing_members;
CREATE INDEX routing_members_model ON routing_group_members(builtin_model_id);
