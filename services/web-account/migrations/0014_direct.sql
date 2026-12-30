-- Only consent and an attempt identifier. No addresses or SDP.
ALTER TABLE bindings ADD COLUMN rtc_v1 boolean NOT NULL DEFAULT false;
ALTER TABLE connections ADD COLUMN rtc_attempt uuid;
