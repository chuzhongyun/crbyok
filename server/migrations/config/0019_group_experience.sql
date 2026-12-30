ALTER TABLE routing_groups ADD COLUMN policy_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(policy_json));
ALTER TABLE routing_groups ADD COLUMN mode TEXT NOT NULL DEFAULT 'ordered';
UPDATE routing_groups AS g SET mode=CASE WHEN strategy='quota' THEN 'usage' ELSE strategy END,
policy_json=json_object('affinity',CASE WHEN prefer_previous THEN 'session' ELSE 'turn' END,'position',rowid,
'rules',json((SELECT json_group_array(json_object('min_input',min_input,'images',json(CASE WHEN prefer_images=1 THEN 'true' ELSE 'false' END),'effort',prefer_effort,'targets',json_array(target))) FROM
(SELECT *,coalesce(builtin_model_id,plugin_model_id) AS target FROM routing_group_members WHERE group_id=g.id AND (min_input>0 OR prefer_images OR prefer_effort<>'') ORDER BY priority))));
ALTER TABLE routing_groups DROP COLUMN strategy;
ALTER TABLE routing_groups DROP COLUMN prefer_previous;
ALTER TABLE routing_group_members DROP COLUMN min_input;
ALTER TABLE routing_group_members DROP COLUMN prefer_images;
ALTER TABLE routing_group_members DROP COLUMN prefer_effort;
ALTER TABLE routing_group_members ADD COLUMN options_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(options_json));
CREATE TABLE routing_group_versions (
    group_id TEXT NOT NULL REFERENCES routing_groups(id) ON DELETE CASCADE,
    revision TEXT PRIMARY KEY NOT NULL,
    saved_at_ms INTEGER NOT NULL,
    snapshot TEXT NOT NULL CHECK(json_valid(snapshot))
);
CREATE INDEX routing_versions_by_group ON routing_group_versions(group_id,saved_at_ms DESC);
