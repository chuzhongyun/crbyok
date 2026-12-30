import { isPluginEnabled } from "../shared/utils/modelProvider";
import {
  cursorPage,
  settingsPage,
  groupPage,
  destination,
  providerPage,
  pluginPage,
} from "../routes/destinations";
import type { Provider, PluginDescriptor, RoutingGroup } from "../api/generated";

export type SearchItem = { label: string; parent: string; to: string; words: string };
export function searchItems(
  cursor: string,
  providers: Provider[] = [],
  plugins: PluginDescriptor[] = [],
  groups: RoutingGroup[] = [],
) {
  const items: SearchItem[] = [];
  function add(label: string, parent: string, to: string, words = "") {
    items.push({ label, parent, to, words });
  }
  const settings = t("设置"),
    routing = t("路由组"),
    sources = t("供应商"),
    models = t("模型");
  add(t("图片生成"), cursor, cursorPage("features", "image"), "生图 绘图 image imagem");
  add(t("生成提交信息"), cursor, cursorPage("features", "commit"), "commit 提交 提示词 prompt");
  add(t("调用记录"), t("用量概览"), "/calls", "日志 log history");
  add(t("详细模式"), settings, settingsPage("advanced", "detailed"), "请求体 响应流 日志 request logs");
  add(t("本地 CA 证书"), cursor, cursorPage("diagnose", "ca"), "证书 CA 信任 certificate");
  add("Tab", cursor, cursorPage("features", "tab"), "补全");
  add("Agent Review", cursor, cursorPage("features", "review"), "代码审查 提示词 自动审批 prompt");
  add(t("远端会话兼容"), cursor, cursorPage("diagnose", "relay"), "molten 实验性功能");
  add(t("功能"), cursor, cursorPage("features"), "功能配置");
  add(t("诊断"), cursor, cursorPage("diagnose"), "高级 网络 协议");
  add(t("运行自检"), cursor, cursorPage("diagnose", "selftest"), "重启 restart");
  add(t("可用模型"), cursor, cursorPage("models"), "未显示 找不到模型 隐藏");
  add(t("图片模型"), models, "/models?client=cursor&purpose=image", "image models");
  add(t("模型"), t("模型与服务"), "/models", "供应商与模型");
  add(sources, t("模型与服务"), "/providers", "供应商与模型");
  add(t("从本机 Magpie 导入"), sources, "/providers?new=1&focus=magpie", "import");
  add(t("插件市场"), t("插件管理"), "/plugins?tab=marketplace", "扩展 安装 plugin");
  add(t("插件管理"), t("工具"), "/plugins", "扩展 更新 运行时");
  add(t("远程控制"), t("工具"), "/remote", "手机 remote");
  for (const [label, focus] of [
    [t("配对"), "pairing"],
    [t("已配对设备"), "devices"],
    [t("开放的客户端"), "clients"],
    [t("网络与中继设置"), "network"],
    [t("手机端近期操作审计"), "audit"],
    [t("通知"), "notify"],
  ])
    add(label, t("远程控制"), destination("/remote", { focus }));
  add(t("用量统计"), t("调用记录"), "/usage", "统计 token 数据概览");
  add(t("外部 API 密钥"), settings, "/api-service", "key 网关");
  add(t("端口设置"), settings, settingsPage("network", "ports"), "代理 port");
  add(t("出站代理"), settings, settingsPage("network", "proxy"), "proxy");
  add(t("默认请求头"), settings, settingsPage("network", "headers"), "headers");
  add(t("全局脱敏"), settings, settingsPage("privacy", "privacy"), "隐私 敏感信息 审查");
  add(t("存储与数据"), settings, settingsPage("storage"), "清理 配额 对话");
  add(t("便携归档导出与导入"), settings, settingsPage("storage", "archive"), "导入 备份 backup import");
  add(t("运行与诊断"), settings, settingsPage("advanced", "runtime"), "诊断包 导出 日志 高级");
  add(t("开发者模式"), settings, settingsPage("advanced", "developer"), "developer");
  add(t("关于与更新"), settings, settingsPage("about"), "版本 update");
  add(t("常规"), settings, settingsPage("general"), "语言 主题 外观 窗口 开机 theme language");
  add(cursor, t("客户端"), "/harness/cursor", "cursor grok");
  add("Codex", t("客户端"), "/harness/codex");
  add("Claude Code", t("客户端"), "/harness/claude-code");
  add("Claude Desktop", t("客户端"), "/harness/claude-desktop");
  add(t("界面汉化"), "Claude Desktop", "/harness/claude-desktop?focus=localization", "zh 中文 语言包");
  add(t("首页"), t("日常使用"), "/");
  add(t("操作历史"), settings, "/history", "撤销 undo");
  add(t("回收站"), settings, "/trash", "删除 恢复");
  add(t("个性化"), t("导航"), "/directory", "侧边栏 外观 布局 sidebar layout");
  add(t("操作偏好"), t("个性化"), "/directory?tab=preferences");
  add(t("重新运行配置引导"), settings, "/setup", "添加客户端");
  add(t("API 服务"), t("工具"), "/api-service");
  add(t("新模型"), models, "/discovery", "忽略 规则");
  add("Cursor CLI", cursor, cursorPage("takeover", "cursor-cli"));
  add("Grok CLI", cursor, cursorPage("takeover", "grok-cli"));
  add(t("插件运行时"), t("插件管理"), "/plugins?focus=runtime");
  add(routing, t("模型与服务"), "/routing-groups", "组 模板 发现");
  const policies = [
    [t("被限流时"), "rate-limit", "429 排最后 限流 retry"],
    [t("迟迟不出字"), "first", "首字 超时"],
    [t("成员全都忙"), "wait", "等待 重试"],
    [t("会话保持"), "affinity", "sticky"],
    [t("上下文窗口"), "context", "context"],
    [t("压缩阈值"), "compact", "压缩"],
    [t("最大输出"), "output", "output"],
    [t("推理强度"), "effort", "推理档位 reasoning"],
    [t("隐私与脱敏"), "mask", "审查 脱敏"],
  ];
  if (!groups.length) add(t("高级"), routing, "/routing-groups", policies.flat().join(" "));
  for (const g of groups) {
    add(g.name, routing, groupPage(g.id), "group/" + g.slug);
    for (const [label, focus, words] of policies)
      add(label, routing + " › " + g.name, groupPage(g.id, "advanced", focus), words);
    add(t("规则与策略"), routing + " › " + g.name, groupPage(g.id, "rules"), "权重 手动");
    add(t("最近决策"), routing + " › " + g.name, groupPage(g.id, "recent"), "日志");
  }
  if (!providers.length) add(t("接口凭据"), sources, "/providers?new=1", "密钥 key");
  for (const p of providers) {
    add(p.name, sources, providerPage(p.id), "密钥 key 凭据 API");
    for (const m of p.models)
      add(
        m.display_name || m.model_id,
        models + " › " + p.name,
        destination("/models", { model: m.id }),
        m.model_id,
      );
  }
  if (!plugins.length) add(t("插件账号"), sources, "/plugins?tab=marketplace", "账号 额度 OAuth");
  for (const p of plugins) {
    const name = p.customName || p.name;
    add(name, sources + " › " + t("插件账号"), pluginPage(p.id), "账号 429 登录 额度 oauth account");
    if (!isPluginEnabled(p)) continue;
    for (const provider of p.providers)
      for (const m of provider.models)
        add(m.displayName || m.modelId, models + " › " + name, destination("/models", { model: m.id }), m.modelId);
  }
  return items;
}
const normalize = (s: string) => s.normalize("NFKC").toLowerCase().replace(/\s+/g, "");
export function matchItems(items: SearchItem[], input: string, pathname: string) {
  const term = normalize(input);
  if (!term) return items.slice(0, 6);
  return items
    .map((item) => {
      const label = normalize(item.label);
      const rank =
        label === term
          ? 0
          : label.startsWith(term)
            ? 1
            : normalize(item.words).includes(term)
              ? 2
              : label.includes(term)
                ? 3
                : normalize(item.parent).includes(term)
                  ? 4
                  : 5;
      return { item, rank: rank * 2 + Number(item.to.split("?")[0] !== pathname) };
    })
    .filter((x) => x.rank < 10)
    .sort((a, b) => a.rank - b.rank)
    .map((x) => x.item);
}
