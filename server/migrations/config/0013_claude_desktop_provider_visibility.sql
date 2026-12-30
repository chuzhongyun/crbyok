UPDATE providers
SET enabled_clients_json = json_insert(enabled_clients_json, '$[#]', 'claude_desktop')
WHERE json_type(enabled_clients_json) = 'array'
  AND NOT EXISTS (
      SELECT 1
      FROM json_each(providers.enabled_clients_json)
      WHERE value = 'claude_desktop'
  );
