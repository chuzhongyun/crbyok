"""V4 宝塔站点：仅为管理员回调提供重试入口，保留原有认证和 API 行为。"""
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import sys

APP = Path("/opt/crbyok-web/package")
ROUTE = "    location ~ ^/console/(auth|api)/ {\n"
CALLBACK = "    location = /console/auth/callback {\n"
AGAIN = "/console/sign-in-again"


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def patch(base, html):
    css = re.findall(r'href="(/assets/console-[a-zA-Z0-9_-]+\.css)"', html)
    require(len(css) == 1 and base.count(ROUTE) == 1 and CALLBACK not in base
            and AGAIN not in base, "未识别 V4 后台模板，未修改")
    # Copy the installed location verbatim, including CDN header removal.
    body = base.split(ROUTE)[1].split("\n    }\n")[0]
    check = "        if ($console_args_ok = 0) { return 400; }"
    require(body.count(check) == 1 and "if ($console_allowed = 0)" in body
            and 'proxy_set_header Cookie "$safe_console; $safe_console_login";' in body
            and body.endswith("proxy_pass http://127.0.0.1:9783;")
            and ("origin.guard" not in base or 'proxy_set_header X-CRBYOK-Origin "";' in body),
            "站点代理规则与 V4 不符，未修改")
    body = body.replace(check, check + """
        absolute_redirect off;
        if ($args ~ "(^|&)error=") { return 303 /console/sign-in-again; }
        if ($arg_code = "") { return 303 /console/sign-in-again; }
        if ($arg_state = "") { return 303 /console/sign-in-again; }
        proxy_intercept_errors on;
        error_page 401 403 = @console_retry;""")
    page = f"""<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>CR BYOK · 重新登录</title><link rel="stylesheet" href="{css[0]}">
<main class="signin"><strong>CR BYOK</strong><h1>请重新登录</h1>
<p>登录已过期或验证未完成。若刚绑定验证器，请等待下一组动态验证码，再用密码和新验证码登录。请勿刷新旧登录页。</p>
<p>若仍无法登录，请联系站长检查员工权限和身份服务。</p>
<p lang="en">Sign-in expired or incomplete. If you just set up your authenticator, wait for the next code and sign in again. If this continues, contact the site owner.</p>
<a class="primary" href="/console/auth/login">重新登录 · Sign in again</a></main></html>"""
    extra = CALLBACK + body + """
    }
    location @console_retry {
        absolute_redirect off;
        return 303 /console/sign-in-again;
    }
    location = /console/sign-in-again {
        if ($request_method != GET) { return 405; }
        if ($is_args) { return 400; }
        default_type text/html;
        charset utf-8;
        return 200 '""" + page.replace("\n", "") + """';
    }
"""
    return base.replace(ROUTE, extra + ROUTE)


def update(s, undo):
    path = s.PRIV / "origin/default.conf"
    backup = s.PRIV / "console-callback.before"
    base = (s.ENV.parent / "site.conf").read_text()
    changed = patch(base, (s.APP / "bundle/dist/console.html").read_text())
    old = path.read_text()
    require(old in (base, changed), "检测到站点自定义改动，未覆盖")
    target = base if undo else changed
    if old != target:
        if undo:
            require(backup.is_file() and backup.read_text() == base, "原始备份不匹配，未修改")
        else:
            s.write(backup, base)
        s.write(path, target)

    def reload_site():
        s.dc("exec", "-T", "site", "nginx", "-t", timeout=30)
        s.dc("exec", "-T", "site", "nginx", "-s", "reload", timeout=30)

    try:
        reload_site()
    except BaseException:
        if old != target:
            s.write(path, old)
            print("已还原原配置，正在重新检查并加载", file=sys.stderr)
            reload_site()
        raise


def main():
    os.umask(0o077)
    require(sys.platform == "linux" and os.geteuid() == 0 and sys.flags.isolated
            and sys.argv[1:] in ([], ["--undo"]),
            "用法：在服务器 root 终端运行 python3 -I -B console_callback.py [--undo]")
    require((APP / "setup.py").is_file(), "找不到已安装的宝塔 V4")
    os.environ.update(PATH="/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                      DOCKER_HOST="unix:///var/run/docker.sock")
    sys.path.insert(0, str(APP))
    with open("/run/crbyok-web.lock", "a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit("另一次维护正在进行，请等待结束")
        import setup as s
        require((s.ROOT / "installed").is_file() and not (s.ROOT / "switch.json").exists()
                and (s.PRIV / "console.env").is_file(), "请先完成 V4 安装或升级")
        c = json.loads(s.CONFIG.read_text())
        s.command_ready()
        s.select_compose(c)
        undo = bool(sys.argv[1:])
        update(s, undo)
        print("已恢复原站点配置。" if undo else "已启用管理员登录重试页。",
              "请从 https://" + s.host(c, "web") + "/console/ 重新登录。")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        sys.exit("命令未完成，请检查站点配置与 Docker 服务状态")
