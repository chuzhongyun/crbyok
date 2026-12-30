-- Random references prevent account owners from inferring site-wide activity from sequence gaps.
ALTER TABLE security_events ADD COLUMN public_ref uuid NOT NULL DEFAULT gen_random_uuid() UNIQUE,
 ADD COLUMN read_at timestamptz;
CREATE FUNCTION visible_activity(owner_id uuid, browser uuid, full_access boolean)
RETURNS SETOF security_events LANGUAGE sql STABLE AS $$
 SELECT e.* FROM security_events e WHERE account_id=owner_id
 AND occurred_at>now()-interval '30 days'
 AND (device_id IS NULL OR full_access OR device_id=browser
 OR EXISTS(SELECT FROM browser_grants g WHERE g.account_id=owner_id AND g.binding_id=e.device_id
     AND g.browser_id=browser AND g.revoked_at IS NULL))
$$;
