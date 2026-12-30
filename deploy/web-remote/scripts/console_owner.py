"""Root-only V4 maintenance. Only the installed staff realm and current site owner."""
import fcntl
import getpass
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode
from uuid import UUID, uuid4
import warnings

APP = Path("/opt/crbyok-web/package")
REALM = "crbyok-staff"


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def email(value):
    require(isinstance(value, str) and len(value) <= 254 and
            re.fullmatch(r"[a-zA-Z0-9._+%-]+@[a-zA-Z0-9.-]+[.][a-zA-Z]{2,63}", value),
            "请输入有效的站长邮箱")
    return value


def read_password(edit):
    with warnings.catch_warnings():
        warnings.simplefilter("error", getpass.GetPassWarning)
        value = getpass.getpass("新密码" + ("（回车保持不变）" if edit else "") + " > ")
        if edit and not value:
            return None
        require(14 <= len(value) <= 128 and all(re.search(pattern, value)
                for pattern in ("[a-z]", "[A-Z]", "[0-9]")), "密码需 14–128 位，包含大小写字母和数字")
        require(value == getpass.getpass("再次输入新密码 > "), "两次密码不同，未修改")
        return value


def unused_invitation(user, address, credentials):
    # The V4 invitation worker creates staff-<invite UUID> before sending mail.
    # An expired invite can disappear from PostgreSQL while its identity remains.
    name = user.get("username", "")
    require(re.fullmatch(r"staff-[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}", name)
            and user.get("email", "").lower() == address.lower()
            and user.get("enabled") is True and user.get("emailVerified") is False
            and not user.get("serviceAccountClientId") and not user.get("federationLink")
            and user.get("firstName") == "Site" and user.get("lastName") == "Staff"
            and set(user.get("requiredActions", ())) == {"VERIFY_EMAIL","UPDATE_PASSWORD","CONFIGURE_TOTP"}
            and credentials == [],
            "该邮箱已有员工身份或已开始激活，无法按空白邀请处理。请完成原邀请或使用其他邮箱。")
    return {"id": str(UUID(user["id"])), "ref": str(UUID(name[6:]))}


def staff_request(kc, secret, op, subject, address=None, password=None, invitation=None):
    """Runs only in the identity container network namespace."""
    require(op in ("show", "create", "edit", "available", "retire"), "无效操作")
    token = kc.token(REALM, "staff-invites", secret)

    def users(path="", method="GET", body=None):
        req = kc.Request(kc.BASE + "/admin/realms/" + REALM + "/users" + path,
                         data=json.dumps(body).encode() if body is not None else None,
                         method=method, headers={"Authorization": "Bearer " + token,
                                                "Content-Type": "application/json"})
        with kc.http.open(req, timeout=15) as response:
            if response.status == 201:
                return str(UUID(response.headers["Location"].rsplit("/", 1)[-1]))
            data = response.read()
            return json.loads(data) if data else None

    def pending(uid):
        path = "/" + str(UUID(uid))
        user = users(path)
        require(user.get("id") == uid, "邀请身份不一致")
        return unused_invitation(user, email(address), users(path + "/credentials"))

    if op == "available":
        found = users("?" + urlencode({"email": email(address), "exact": "true"}))
        if not found:
            return {"available": True}
        require(subject and len(found) == 1 and found[0].get("email", "").lower() == address.lower(),
                "该邮箱已有员工身份，未作修改。")
        if found[0].get("username") == "owner-" + str(UUID(subject)):
            return {"available": True}
        return {"invitation": pending(found[0]["id"])}
    if op == "retire":
        require(pending(subject)["ref"] == invitation, "邀请已变更，请重新检查")
        # Keep old links and any in-flight delivery bound to a disabled, separate subject.
        path = "/" + str(UUID(subject))
        users(path, "PUT", {"enabled": False, "emailVerified": False,
                            "email": "retired-" + subject + "@example.invalid"})
        retired = users(path)
        require(retired.get("enabled") is False and retired.get("email") == "retired-" + subject + "@example.invalid",
                "旧邀请停用未确认，未创建站长")
        return {"retired": True}
    subject = str(UUID(subject))
    if op == "create":
        require(password and address, "缺少初始化信息")
        # A random immutable login name ties retries only to this root-created request.
        username = "owner-" + subject
        found = users("?" + urlencode({"username": username, "exact": "true"}))
        if found:
            require(len(found) == 1 and found[0]["username"] == username and
                    found[0]["email"].lower() == address.lower(),
                    "上次创建尚未完成。请用原邮箱重试，不会接管其他身份。")
            subject = str(UUID(found[0]["id"]))
            users("/" + subject + "/reset-password", "PUT",
                  {"type": "password", "value": password, "temporary": False})
        else:
            subject = users(method="POST", body={
                "username": username, "firstName": "Site", "lastName": "Owner",
                "email": email(address), "emailVerified": True, "enabled": True,
                "requiredActions": ["CONFIGURE_TOTP"],
                "credentials": [{"type": "password", "value": password, "temporary": False}],
            })
    path = "/" + subject
    user = users(path)
    require(user["id"] == subject and user.get("enabled") and not user.get("serviceAccountClientId"),
            "站长身份异常或已停用，未授权。请检查站点或使用 console-recover。")
    if op == "edit":
        changes = {}
        if address:
            changes.update(email=email(address), emailVerified=True)
        if password:
            changes["credentials"] = [{"type": "password", "value": password, "temporary": False}]
        require(changes, "没有修改")
        users(path, "PUT", changes)
        users(path + "/logout", "POST")
        user = users(path)
    require(user.get("emailVerified") and (not address or user["email"].lower() == address.lower()),
            "无法确认站长邮箱，请检查后重试")
    return {"id": subject, "email": email(user["email"])}


def identity(s, **args):
    container = s.dc("ps", "-q", "identity", capture=True)
    require(re.fullmatch("[0-9a-f]{12,64}", container), "身份服务未运行")
    pid = s.run("docker", "inspect", "-f", "{{.State.Pid}}", container, capture=True)
    require(pid.isdigit() and int(pid) > 1, "身份服务未就绪")
    secret = s.readenv("cleanup").get("STAFF_INVITE_SECRET")
    require(secret, "请先完成 V4 员工域部署")
    try:
        output = s.run("nsenter", "--target", pid, "--net", "--", sys.executable, "-I", "-B",
                       Path(__file__).resolve(), "--staff-worker", capture=True,
                       data=json.dumps(dict(secret=secret, **args)).encode())
    except subprocess.CalledProcessError as error:
        # The worker has already printed the precise reason on stderr.
        raise SystemExit(error.returncode) from None
    return json.loads(output)


def manage(s, config, op):
    require(op in ("console-add", "console-edit"), "请使用 console-add 或 console-edit")
    if config.get("cdn"):
        print(getattr(s, "CDN_WARNING", "注意：HTTP 回源会明文传输网页登录凭据。"))
    issuer = "https://" + s.host(config, "auth") + "/realms/" + REALM
    require(re.fullmatch(r"https://[a-z0-9.-]+(:[0-9]+)?/realms/crbyok-staff", issuer), "身份域名异常")

    def query(statement):
        return s.sql("accounts-db", statement, capture=True)

    owners = json.loads(query("""SELECT coalesce(json_agg(json_build_object(
        'ref',ref,'issuer',issuer,'subject',subject,'enabled',enabled,'version',version)), '[]')
        FROM site.staff WHERE role='owner';"""))
    active = [row for row in owners if row["enabled"]]
    edit = op == "console-edit"
    previous = None
    if edit:
        require(len(active) == 1 and active[0]["issuer"] == issuer, "没有唯一可编辑的在用站长，请核对当前身份域")
        row = active[0]
        ref, subject = str(UUID(row["ref"])), str(UUID(row["subject"]))
        version = int(row["version"])
        previous = identity(s, op="show", subject=subject)["email"]
        print("当前站长邮箱", previous)
    else:
        require(not owners, "已有站长，请用 console-edit。身份丢失请使用 console-recover。")
    address = email(s.ask("站长邮箱（回车保持不变）" if edit else "首位站长邮箱", previous or ""))
    changed = address.lower() != (previous or "").lower()
    if not edit:
        # Reuse only an unfinished local creation whose identity may already exist.
        ref = str(UUID(query(f"""SELECT coalesce((SELECT actor FROM site.audit
            WHERE action='cli_create' AND result='started' ORDER BY at DESC LIMIT 1),'{uuid4()}'::uuid);""")))
        subject = ref
    retired = None
    protect = ""
    if changed:
        check = identity(s, op="available", subject=None if edit else subject, address=address)
        if "invitation" in check:
            require(not edit, "编辑时不可占用已邀请的邮箱")
            retired = str(UUID(check["invitation"]["id"]))
            invite = str(UUID(check["invitation"]["ref"]))
            # Never match by address alone. Email is syntax checked and hex encoded for SQL.
            encoded = address.lower().encode("ascii").hex()
            blocked = f"""EXISTS(SELECT FROM site.staff)
                OR EXISTS(SELECT FROM site.audit WHERE result='activated' OR
                          (action='cli_create' AND result='applied'))
                OR EXISTS(SELECT FROM site.invites WHERE
                    (ref='{invite}' OR subject='{retired}') AND (
                      kind<>'init' OR role<>'owner' OR ref<>'{invite}' OR
                      (subject IS NOT NULL AND subject<>'{retired}') OR
                      (issuer IS NOT NULL AND issuer<>'{issuer}') OR
                      (email<>'' AND lower(email)<>convert_from(decode('{encoded}','hex'),'UTF8'))))"""
            require(query("SELECT (" + blocked + ");") == "f",
                    "站点已有员工、激活记录或邀请不匹配，已停止，原身份未修改。")
            protect = f"""PERFORM 1 FROM site.invites WHERE ref='{invite}' FOR UPDATE;
                IF {blocked} THEN RAISE EXCEPTION 'invitation changed'; END IF;"""
            print("发现未激活、未设置密码或验证器的旧邀请。将停用旧身份并用原邮箱新建站长，旧链接不能用于新账号。")
            require(s.ask("确认作废旧邀请请输入 REPLACE") == "REPLACE", "已取消，原邀请未修改")
    password = read_password(edit)
    if not changed and not password:
        print("没有变更")
        return
    if changed:
        print("请先核验邮箱归属。确认后将标记为已验证，不发送邮件。")
    if edit:
        print("将注销该站长的管理会话，保留原验证器。")
    else:
        print("将取消未完成的首位站长邀请。")
    require(s.ask("确认操作，请再次输入站长邮箱").lower() == address.lower(), "邮箱不一致，已取消")
    request = str(uuid4())
    action = "cli_edit" if edit else "cli_create"
    guard = f"""ref='{ref}' AND enabled AND role='owner' AND issuer='{issuer}' AND subject='{subject}'"""
    if edit:
        prepare = f"""UPDATE site.staff SET version=version+1,
            login_after=greatest(login_after,floor(extract(epoch FROM clock_timestamp()))::bigint)
            WHERE {guard} AND version={version};
            IF NOT FOUND THEN RAISE EXCEPTION 'owner changed'; END IF;
            DELETE FROM site.sessions WHERE staff='{ref}';"""
    else:
        prepare = f"""{protect}
            UPDATE site.invites SET consumed=true,email='' WHERE kind='init' AND NOT consumed;
            PERFORM 1 FROM site.settings FOR UPDATE;
            IF EXISTS(SELECT FROM site.staff WHERE role='owner') THEN RAISE EXCEPTION 'owner exists'; END IF;"""
    query(f"""DO $$ BEGIN {prepare}
        INSERT INTO site.audit(actor,role,action,request,result)
        VALUES('{ref}','owner','{action}','{request}','started'); END $$;""")
    try:
        if retired:
            identity(s, op="retire", subject=retired, invitation=invite, address=address)
            query(f"""INSERT INTO site.audit(actor,role,action,target,request,result)
                VALUES('{ref}','owner','cli_retire_invite','{invite}','{request}','applied');""")
        result = identity(s, op="edit" if edit else "create", subject=subject,
                          address=address if changed else None, password=password)
        actual = str(UUID(result["id"]))
        if edit:
            require(actual == subject, "身份不匹配")
            finish = f"""UPDATE site.staff SET login_after=greatest(login_after,
                floor(extract(epoch FROM clock_timestamp()))::bigint)
                WHERE {guard} AND version={version+1};
                IF NOT FOUND THEN RAISE EXCEPTION 'owner changed'; END IF;
                DELETE FROM site.sessions WHERE staff='{ref}';"""
        else:
            finish = f"""PERFORM 1 FROM site.settings FOR UPDATE;
                IF EXISTS(SELECT FROM site.staff WHERE role='owner') THEN RAISE EXCEPTION 'owner exists'; END IF;
                INSERT INTO site.staff(ref,issuer,subject,role) VALUES('{ref}','{issuer}','{actual}','owner');"""
        query(f"""DO $$ BEGIN {finish}
            INSERT INTO site.audit(actor,role,action,request,result)
            VALUES('{ref}','owner','{action}','{request}','applied'); END $$;""")
    except BaseException:
        query(f"""INSERT INTO site.audit(actor,role,action,request,result)
            VALUES('{ref}','owner','{action}','{request}','incomplete');""")
        print("操作未完成，请核对身份状态后重试。已注销的会话不会恢复。", file=sys.stderr)
        raise
    print("站长已更新。" if edit else "首位站长已创建。", "登录地址 https://" + s.host(config, "web") + "/console/")
    print("请用站长邮箱和密码登录。首次绑定验证器后，若提示重新登录，请再输入密码和新的动态验证码。")


def main():
    os.umask(0o077)
    require(sys.platform == "linux" and os.geteuid() == 0 and sys.flags.isolated,
            "请在服务器 root 终端使用 python3 -I -B console_owner.py console-add 或 console-edit")
    require((APP / "setup.py").is_file() and (APP / "identity.py").is_file(), "找不到已安装的宝塔 V4")
    sys.path.insert(0, str(APP))
    if sys.argv[1:] == ["--staff-worker"]:
        import identity as kc
        try:
            print(json.dumps(staff_request(kc, **json.load(sys.stdin))))
        except HTTPError as exc:
            if exc.code == 409:
                sys.exit("邮箱已被员工域占用。请换用未登记的邮箱。")
            sys.exit(f"管理员身份操作失败 HTTP {exc.code}，请核对密码策略和员工域配置")
        except (URLError, OSError, KeyError, ValueError):
            sys.exit("无法确认员工身份操作结果，请核对后重试")
        return
    require(len(sys.argv) == 2 and sys.argv[1] in ("console-add","console-edit"),
            "用法：python3 -I -B console_owner.py console-add 或 console-edit")
    require(sys.stdin.isatty(), "请在交互式终端中运行，密码不可通过参数或管道传入")
    os.environ.update(PATH="/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                      DOCKER_HOST="unix:///var/run/docker.sock")
    with open("/run/crbyok-web.lock", "a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit("另一次维护正在进行，请等待结束")
        import setup as s
        require((s.ROOT/"installed").is_file() and not (s.ROOT/"switch.json").exists()
                and (s.PRIV/"console.env").is_file(), "请先完成 V4 安装或升级")
        c = json.loads(s.CONFIG.read_text())
        s.command_ready()
        s.select_compose(c)
        manage(s, c, sys.argv[1])


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError, EOFError, getpass.GetPassWarning):
        sys.exit("命令未完成，请核对 V4 服务与终端状态")
    except KeyboardInterrupt:
        sys.exit("已中断，请核对站长状态")
