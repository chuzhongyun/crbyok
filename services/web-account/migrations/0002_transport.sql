ALTER TABLE connections ADD COLUMN paired boolean NOT NULL DEFAULT false;
CREATE UNIQUE INDEX connection_owner ON connections(binding_id,browser_id);
CREATE VIEW live_links AS
SELECT c.*,d.signing AS owner,d.noise AS desktop_noise,d.proof AS desktop_proof,
       b.signing AS browser_signing,b.noise AS browser_noise,b.proof AS browser_proof,b.label AS browser_label
FROM connections c
JOIN accounts a ON a.id=c.account_id AND a.state='active' AND a.trust_epoch=c.trust_epoch
JOIN web_sessions s ON s.id_digest=c.session_digest AND s.session_epoch=a.session_epoch
    AND s.browser_id=c.browser_id AND s.idle_until>now() AND s.expires_at>now()
JOIN bindings d ON d.id=c.binding_id AND d.revoked_at IS NULL AND NOT d.paused
    AND d.trust_epoch=c.trust_epoch AND d.generation=c.generation AND d.policy_version=c.policy_version
    AND d.last_seen>now()-interval '10 seconds'
JOIN browsers b ON b.id=c.browser_id AND b.revoked_at IS NULL AND b.trust_epoch=c.trust_epoch
WHERE c.expires_at>now();
