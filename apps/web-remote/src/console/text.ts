// Staff pages use a separate catalog and never import the user application.
let english = navigator.language.startsWith("en");
try {
  const preferred = sessionStorage.getItem("crbyok-console-language");
  if (preferred === "en" || preferred === "zh-CN") english = preferred === "en";
} catch {
  /* Optional preference */
}
document.documentElement.lang = english ? "en" : "zh-CN";
export function switchLanguage() {
  english = !english;
  try {
    sessionStorage.setItem("crbyok-console-language", english ? "en" : "zh-CN");
  } catch {
    /* Optional preference */
  }
  document.documentElement.lang = english ? "en" : "zh-CN";
}
export function t(zh: string, en: string) {
  return english ? en : zh;
}
export function label(key: string) {
  const names: Record<string, [string, string]> = {
    staff_disable: ["停用员工账号", "Disable staff account"],
    staff_enable: ["启用员工账号", "Enable staff account"],
    staff_sign_out: ["强制员工退出", "Sign staff member out"],
    staff_admin: ["设为网站管理员", "Assign administrator role"],
    staff_support: ["设为客服", "Assign support role"],
    staff_auditor: ["设为审计员", "Assign auditor role"],
    init: ["首次设置站长", "Set up site owner"],
    recover: ["恢复站长权限", "Recover site ownership"],
    invite: ["邀请员工", "Invite staff"],
    activated: ["已激活", "Activated"],
    exported: ["已导出", "Exported"],
    transfer: ["交接站长", "Transfer ownership"],
    batch_ban: ["批量封禁", "Ban selected"],
    batch_unban: ["批量解封", "Unban selected"],
    batch_sign_out: ["批量下线", "Sign out selected"],
    overview: ["站点概览", "Overview"],
    users: ["注册用户", "Members"],
    cases: ["申诉与请求", "Cases"],
    site: ["站点运营", "Site"],
    security: ["安全策略", "Security"],
    approvals: ["待复核", "Reviews"],
    staff: ["管理员", "Staff"],
    audit: ["管理审计", "Audit"],
    health: ["服务健康", "Health"],
    admin: ["网站管理员", "Administrator"],
    owner: ["站长", "Owner"],
    auditor: ["审计员", "Auditor"],
    support: ["客服", "Support"],
    registered: ["注册人数", "Registrations"],
    verified: ["已验证邮箱", "Verified emails"],
    banned: ["封禁中", "Banned"],
    week: ["近七天新增", "Joined this week"],
    ban: ["封禁账号", "Ban account"],
    unban: ["解除封禁", "Lift ban"],
    sign_out: ["强制下线", "Require sign-in"],
    sign_out_all: ["全站退出", "Sign everyone out"],
    session_limit: ["会话时限", "Session limit"],
    stop: ["紧急停用远控", "Stop remote access"],
    resume: ["恢复远控", "Resume access"],
    maintenance: ["进入维护", "Start maintenance"],
    normal: ["结束维护", "End maintenance"],
    close_admission: ["暂停新用户接入", "Pause new admissions"],
    open_admission: ["恢复新用户接入", "Resume admissions"],
    announcement: ["发布公告", "Publish notice"],
    abuse: ["违规使用", "Abuse"],
    appeal: ["申诉复核", "Appeal"],
    privacy: ["个人资料请求", "Data request"],
    review: ["转交复核", "Escalate"],
    upheld: ["维持原处置", "Uphold"],
    accepted: ["申诉通过", "Accept appeal"],
    contact: ["联系支持", "Contact support"],
    disable: ["停用", "Disable"],
    enable: ["启用", "Enable"],
    applied: ["已生效", "Applied"],
    conflict: ["状态已变更，请刷新后重试", "State changed. Refresh and retry."],
    queued: ["已受理，请在审计中核对结果", "Queued. Check the audit log."],
    pending: ["等待另一位管理员复核", "Awaiting another reviewer"],
    viewed: ["已查看", "Viewed"],
    search: ["查询用户", "Search"],
    email: ["查看邮箱", "Reveal email"],
    export: ["导出审计", "Export audit"],
    login: ["登录", "Sign in"],
    logout: ["退出", "Sign out"],
    authenticated: ["验证成功", "Authenticated"],
    ended: ["已结束", "Ended"],
    approve: ["复核通过", "Approved"],
    case: ["处理请求", "Case decision"],
  };
  return names[key] ? t(...names[key]) : key;
}
