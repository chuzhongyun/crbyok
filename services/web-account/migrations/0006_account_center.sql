ALTER TABLE web_sessions ADD COLUMN public_ref uuid NOT NULL DEFAULT gen_random_uuid() UNIQUE;
ALTER TABLE accounts
 ADD COLUMN nickname text NOT NULL DEFAULT '' CHECK(char_length(nickname)<=64),
 ADD COLUMN locale text CHECK(locale IN ('zh-CN','en')),
 ADD COLUMN theme text CHECK(theme IN ('light','dark')),
 ADD COLUMN verified_email text,
 ADD COLUMN ever_trusted boolean;
-- Legacy rows with no positive evidence remain unknown, never eligible for empty-account recovery.
UPDATE accounts a SET ever_trusted=true WHERE trust_public_key IS NOT NULL OR trust_epoch>1
 OR EXISTS(SELECT 1 FROM bindings WHERE account_id=a.id)
 OR EXISTS(SELECT 1 FROM browsers WHERE account_id=a.id)
 OR EXISTS(SELECT 1 FROM security_events WHERE account_id=a.id AND kind='bound');
ALTER TABLE accounts ALTER COLUMN ever_trusted SET DEFAULT false;
