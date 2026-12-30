ALTER TABLE site.requests DROP CONSTRAINT requests_action_check,
 ADD CONSTRAINT requests_action_check CHECK(action IN ('ban','unban','sign_out','stop','resume','maintenance','normal',
 'close_admission','open_admission','sign_out_all','session_limit','announcement','transfer','batch_ban','batch_unban','batch_sign_out')),
 ADD COLUMN subjects uuid[] NOT NULL DEFAULT '{}',ADD COLUMN revisions bigint[] NOT NULL DEFAULT '{}',
 ADD CONSTRAINT review_targets CHECK(cardinality(subjects)=cardinality(revisions)
  AND CASE WHEN action LIKE 'batch_%' THEN cardinality(subjects) BETWEEN 2 AND 50
           WHEN action='transfer' THEN cardinality(subjects)=1 ELSE cardinality(subjects)=0 END);
