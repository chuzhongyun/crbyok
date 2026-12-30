CREATE TABLE routing_groups (
    id TEXT PRIMARY KEY NOT NULL,
    slug TEXT NOT NULL UNIQUE COLLATE NOCASE,
    name TEXT NOT NULL,
    revision TEXT NOT NULL,
    enabled INTEGER NOT NULL CHECK(enabled IN(0,1)),
    entries_json TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN(0,1))
);
CREATE TABLE routing_group_members (
    group_id TEXT NOT NULL REFERENCES routing_groups(id) ON DELETE CASCADE,
    model_id TEXT NOT NULL REFERENCES provider_models(id) ON DELETE RESTRICT,
    priority INTEGER NOT NULL CHECK(priority>=0),
    enabled INTEGER NOT NULL CHECK(enabled IN(0,1)),
    destination TEXT NOT NULL,
    PRIMARY KEY(group_id,model_id),
    UNIQUE(group_id,priority)
);
CREATE INDEX routing_members_model ON routing_group_members(model_id);
