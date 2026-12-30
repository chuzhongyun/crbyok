-- Keep mutations in the database under a fixed search path. No direct UPDATE of staff by console.
CREATE FUNCTION site.manage_staff(who uuid, target uuid, expected bigint, change text, why text)
RETURNS boolean LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,site AS $$
BEGIN
 IF who=target OR why IS NULL OR why NOT IN ('security','maintenance') OR
    change IS NULL OR change NOT IN ('disable','enable','sign_out','admin','support','auditor')
    OR NOT EXISTS (SELECT FROM site.staff WHERE ref=who AND role='owner' AND enabled) THEN RETURN false; END IF;
 UPDATE site.staff SET version=version+1,login_after=floor(extract(epoch FROM clock_timestamp()))::bigint,
 role=CASE WHEN change IN ('admin','support','auditor') THEN change ELSE role END,
 enabled=CASE change WHEN 'disable' THEN false WHEN 'enable' THEN true ELSE enabled END
 WHERE ref=target AND version=expected AND role<>'owner';
 IF NOT FOUND THEN RETURN false; END IF;
 DELETE FROM site.sessions WHERE staff=target;
 INSERT INTO site.audit(actor,role,action,target,reason,result) VALUES(who,'owner','staff_'||change,target,why,'applied');
 RETURN true;
END $$;
REVOKE ALL ON FUNCTION site.manage_staff FROM PUBLIC;
