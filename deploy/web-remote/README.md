# Web 远控账号制部署

当前桌面 WebRemote 内测包固定接入 `https://remote.cznova.com`。本目录的双域名模板用于独立部署，桌面端需要与实际站点和身份来源一致。禁止为上线改成接收网页传入的中继或认证地址。

```text
专用 Web 域名 → site（HTTPS）
               ├── 静态资源                → dist
               ├── /auth、/api/v1、presence → account → accounts-db
               └── /v1/browser、desktop    → relay → 仅回环的票据接口
独立身份域名   → site → identity（Keycloak）→ identity-db + 运营方 SMTP
安全事件       → account 内置 Rust 任务（只读审计） → 终止旧授权
```

## 准备

1. 站点和身份服务各自使用独立 DNS 名称。主站证书存入 cert_dir 的 fullchain.pem 和 privkey.pem，身份站证书存入同目录下的 identity 子目录。两域名使用同一 HTTPS 端口。域名在容器内必须能解析并使用有效证书，身份站的公网管理接口禁止开放。
2. 复制 config.example.toml 到仓库外。修改域名、端口和目录后，在部署目录运行 `python3 scripts/render.py /私有目录/config.toml /私有目录/rendered`。相对目录按 Compose 文件所在位置解析。保留生成的 compose.env 和 site.conf。所有凭据放在独立、限制访问的绝对路径 secrets_dir 下。禁止将实际凭据、恢复文件和备份放在构建上下文、网站目录或 Git 中。
3. 根据 scripts/test-account-stack.sh 使用的工具准备构建机。根目录执行 `npm --prefix apps/web-remote ci` 和 `npm --prefix apps/web-remote run check`。将 dist 作为完整版本发布，禁止部署开发服务器。验证环境需要独立的 Docker Compose CLI、Python 3.11+、Nginx、OpenSSL 和 Node 22。
4. 在部署目录执行 `bash scripts/validate.sh`。它使用空环境文件解析 Compose 模型，并在临时证书和回环端口下检查 Nginx 方法、路由、回调和转发头。不能据此认定实际镜像启动成功。

## 登录主题与语言

`identity` 只读挂载 `theme/crbyok`。确保容器进程可读主题内的文件和目录。在专用 `crbyok` 身份域设置 `loginTheme=crbyok`、`internationalizationEnabled=true`、`supportedLocales=["zh-CN","en"]`、`defaultLocale=zh-CN`。沿用现有认证流程、客户端和回调地址。已有身份域只需修改上述四项显示配置。不要重新导入测试身份域。

浏览器的登录、注册和找回入口分别由账号服务发起授权，跳转到对应的 Keycloak 表单。保留 `remember` 和 `locale` 查询参数，认证页面使用 `ui_locales` 选择语言。双域名模式下主题偏好按来源独立保存。单域名部署可以共用语言与明暗偏好。

## 独立配置

文件只列必要变量，实际值由运营方生成。数据库密码分别随机生成，禁止复用。确保用户 65532 可写 state/ 及其游标，其他非管理用户不能访问。Compose 环境文件和渲染结果按敏感配置保管。

| 文件 | 变量和约束 |
| --- | --- |
| accounts-db.env | POSTGRES_DB=accounts、POSTGRES_USER、POSTGRES_PASSWORD |
| identity-db.env | POSTGRES_DB=keycloak、POSTGRES_USER、POSTGRES_PASSWORD |
| identity.env | KC_DB_USERNAME、KC_DB_PASSWORD 对应身份库。首次引导临时设置 KC_BOOTSTRAP_ADMIN_USERNAME 和 KC_BOOTSTRAP_ADMIN_PASSWORD，配置后删除临时管理员与上述变量 |
| account.env | DATABASE_URL 指向 accounts-db:5432/accounts，密码需 URL 编码。OIDC_WEB_SECRET 对应机密客户端 web。EVENT_CLIENT_SECRET 只对应 remote-events 只读客户端 |
| relay.env | RELAY_SECRET 为独立 32 字节随机数的小写十六进制编码。只给 relay 与 account |
| cleanup.env | 独立的受限 DATABASE_URL 和 CLEANUP_CLIENT_SECRET。只允许读取账号的 id、issuer、subject、state、identity_removed_at 及更新 identity_removed_at。身份清理只用于此专用 realm |
| state/cursor | 毫秒时间戳。新站点只初始化一次，更新时必须保留原检查点 |

下列命令仅用于首次部署。升级时先停旧事件服务，确认原游标有效并只移交状态目录及游标的权限。

```bash
umask 077
mkdir "$SECRETS_DIR/state" &&
python3 -c 'import time; print(int(time.time()*1000)-604800000)' > "$SECRETS_DIR/state/cursor" &&
chown 65532:65532 "$SECRETS_DIR/state" "$SECRETS_DIR/state/cursor"
```

## 身份配置与启动

1. 先运行 `docker compose --env-file /私有目录/rendered/compose.env up -d --build accounts-db identity-db relay site identity`。身份管理 API 仅从内部网络命名空间使用。管理账号不要发给 Web 进程，禁止上线测试 realm 或 start-dev。
2. 参照 [隔离 realm 配置](tests/realm.py) 在独立的 crbyok realm 配置 SMTP、邮箱验证、强密码策略、暴力破解防护、TOTP 和受限找回流程。找回密码仍需原有第二因素，禁止仅凭邮件替换 MFA。配置 pwd 和 otp 的 AMR 映射，两端必须得到相同 issuer 和 subject。启用用户事件和管理事件，保留至少 30 天，关闭敏感表示和令牌日志。测试脚本只用于回环环境。
3. web 机密客户端只允许 `https://<WEB_HOST>/auth/callback`。desktop 公开客户端使用 S256，回调仅允许 127.0.0.1 动态端口的 /callback，访问令牌需包含 web 受众。禁止密码直通。remote-events 服务账号只授予 realm-management 的 view-events 和 kc-admin-api 默认作用域，关闭交互授权。私有事件读取指向回环 Keycloak，禁止经公网转发。remote-cleanup 是独立服务客户端，使用 kc-admin-api 默认作用域，只能在专用 realm 管理用户。测试用 manage-users 具备高权限，正式环境应限制到需清理的普通用户。禁止把清理凭据注入主站、账号服务或审计进程。
4. 运行 `docker compose --env-file /私有目录/rendered/compose.env up -d --build`，用同一环境的 `docker compose ps` 检查状态。禁止公开 PostgreSQL、内部票据接口、身份管理、指标和探活地址。部署必须使用单个账号进程，账号目录启动时会废弃旧在线代次和连接。Web 只通过 HTTPS 访问，桌面只出站连接。
5. 监控进程健康、外部证书到期时间、登录和邮件失败率、/metrics 内部计数和事件检查点更新时间。检查点持续不更新或有跨账号访问迹象时，停止 account 和 relay，关闭 Web 入口。事件故障恢复后核对遗漏时间段，禁止删除检查点来消除告警。不要在反代、CDN 或错误上报中记录请求参数、头部、邮箱、文件内容或 WebSocket 帧。

## 备份与恢复

在维护窗口停止写入后执行 `bash scripts/backup.sh /私有目录/rendered/compose.env /加密备份目录`。脚本只校验备份目录和校验和，完整可恢复性需要另做还原演练。每次注销都会留下阻止旧主体复用的记录，清理进程每 30 秒检查并异步删除身份服务用户。监控数据库中 state 为 deleted 且 identity_removed_at 为空的积压。单独保护和备份环境变量、凭据、身份服务密钥、事件游标和证书。禁止把用户的恢复文件上传至服务器。

在独立实例还原两份归档，停用身份清理任务并阻断公网，先对恢复后的账号库运行 `docker compose --env-file /私有目录/rendered/compose.env run --rm --no-deps account freeze-restored`。确认旧会话、票据、挑战和在线连接无效。核对备份之后的注销、撤销与身份事件，补齐撤销记录，再决定是否恢复服务。不能仅凭旧库中的电脑凭据直接放行。回滚仅允许已验证的账号版，否则保持 Web 关闭。不得恢复邀请入口或回滚用户的手机配对表。

## 验证范围

在仓库根先执行 `npm --prefix apps/web-remote run build`，再执行 `bash deploy/web-remote/scripts/test-account-stack.sh all`。需要 Nginx、OpenSSL、PostgreSQL 服务和备份工具、Java 21、Python 3、Playwright Chromium 与项目构建环境。脚本按固定摘要准备 Keycloak 和 Mailpit。测试栈使用本机隔离进程、临时密钥和独立端口。另执行 `bash deploy/web-remote/scripts/smoke-test.sh` 验证中继和重连。公网注册开放前需额外验证容器、真实 SMTP、备份恢复、密钥轮换、限流与告警、真实 Cursor、真机和独立安全评审。

### 并发登录与代理回归

从仓库根运行。先构建一次 Web 产物，再逐组启动独立测试栈。运行中不要修改脚本或重建 dist。CDN 演练使用本机第二个 Nginx 监听端口转发到 HTTP 源站，需要本地部署资料 `docs/web-remote-baota/setup.py`，不会连接生产 CDN。双域名场景用 localhost 和 127.0.0.1 隔离两个来源。每组分别生成临时 CA、测试身份域和仅限 Unix 套接字访问的 PostgreSQL 数据库。

```bash
set -e
CRBYOK_DATA_DIR="$(mktemp -d)" npm --prefix apps/web-remote run check
CRBYOK_DATA_DIR="$(mktemp -d)" npm --prefix apps/web-remote run test:auth
for mode in single-tls single-cdn dual-tls dual-cdn; do
  TEST_TOPOLOGY="$mode" bash deploy/web-remote/scripts/test-account-stack.sh all
done
cargo build --locked --release -p web-account
```

每组先运行 20 轮四标签冷启动和逆序取消，再让同一出口的 20 个独立浏览器上下文读取登录表单。后续用临时邮箱和真实动态验证码核对同一用户的两个成功回调、数据库会话数量和员工复验。员工和用户使用同一浏览器上下文，点击身份服务生成的重启链接。单域名先退出员工，双域名先退出用户，分别断言另一方的会话和 CSRF 值保持有效。最后一条命令用于恢复默认构建特性，生产镜像不启用测试 CA。

## V4 验证与运行边界

- 生产 Compose 有两个 PostgreSQL 库和 relay、site、identity、account、cleanup、console 八项服务。账号服务直接读取身份事件并原子保存游标。删除独立 Node 事件任务，浏览器构建与端到端测试仍在开发机使用 Node。部署前应核实应用角色拥有 public 建表权限，site 模式由 remote_app 持有。迁移完成后由数据库所有者执行 scripts/console-roles.sql，再启动目录同步和管理服务。管理库使用独立的 remote_console 与 remote_directory 角色。
- 用户中心入口为 /account/。网站后台入口为 /console/，独立员工域 crbyok-staff，回调 /console/auth/callback。宝塔支持源站 HTTPS 和仅 CDN 证书两种模式。两种模式都启用员工域、邀请与事件同步，浏览器始终使用 HTTPS。HTTP 回源会明文传输管理凭据，请隔离回源链路或使用加密隧道。公网严禁直接开放身份管理端口。
- 在 account.env 中单独设定 WEB_BROWSER_APPROVAL=1 和 WEB_RTC=1，可选择开放单机登记和直连协商。缺省均关闭。修改后重建账号服务，原控制连接必须重新鉴权。直连还需桌面授权及浏览器本次同意。保留 WSS 控制链路，双方选定直连后业务帧走独立 Noise 通道。当前桌面仅提供一个可达 IPv4 的 ICE-lite 候选，不配置 STUN、TURN。不可达时保留加密中继。控制中断时关闭数据通道，结果不明的写操作不自动重放。
- 在开发机先运行 `cargo build --locked -p web-account`，再运行 `bash deploy/web-remote/scripts/test-v3-migration.sh docs/crbyok-web-remote-baota-v3.zip`。后者只使用临时 Unix socket PostgreSQL、原包的前四份迁移及合成数据，不连接正式数据库。独立 Linux Docker 的完整升级与恢复演练仍需另行完成。


### 宝塔 V4 站长维护

服务器已完成安装后，可将 [console_owner.py](scripts/console_owner.py) 单独上传至服务器 `/root/`。在 root 交互终端运行 `python3 -I -B /root/console_owner.py console-add` 创建首位站长，或将末尾改为 `console-edit` 修改当前站长的邮箱、密码。无需重建镜像。邮箱由操作者确认并标记为已验证，不发邮件。首次登录需绑定验证器。编辑保留原验证器并注销旧管理会话。请勿开放 Keycloak 管理接口。离线测试命令为 `python3 -I -B deploy/web-remote/tests/console_owner_test.py`。

#### 管理员登录过期或首次绑定验证器

请关闭旧登录页，重新打开站点的 `/console/`，用员工邮箱和密码登录。刚绑定验证器时，等下一组动态验证码出现后再登录一次。绑定操作本身可能不包含本次登录所要求的密码和动态验证码两项认证记录。不要刷新、转发或收藏带授权码的回调链接，无需重新创建站长。

已安装的宝塔 V4 可单独上传 [console_callback.py](scripts/console_callback.py) 至 `/root/`，以 root 运行 `python3 -I -B /root/console_callback.py`。脚本将原配置备份至 `/opt/crbyok-web/private/console-callback.before`，只改站点运行配置并平滑重载 Nginx。再次运行同一命令加 `--undo` 可撤销。重新生成站点配置后该页面会被覆盖。该脚本只为过期、缺少授权码和认证被拒绝提供重新登录入口，不更改身份服务、权限或数据库。服务端和前端源码中的分类提示及旧标签页保护随新版交付。离线回归命令为 `python3 -I -B deploy/web-remote/tests/console_callback_test.py`。
