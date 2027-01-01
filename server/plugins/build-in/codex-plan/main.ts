import { defineProviderPlugin } from "crbyok:plugin";
import { account, login, refresh, revoke } from "./oauth.ts";

export default defineProviderPlugin({
  providers: [],
  resources: [{
    type: "chatgpt-plan",
    displayName: {
      "zh-CN": "ChatGPT 账号",
      "en-US": "ChatGPT accounts",
      "pt-BR": "Contas do ChatGPT",
    },
    add: [login],
    refreshBeforeUse: true,
    refresh,
    remove: revoke,
    present(record) {
      const { email, clientId } = account(record);
      return {
        displayName: (email || "ChatGPT") + " · " + clientId.slice(-8),
        description: {
          "zh-CN": "CR BYOK 应用授权 · 使用 ChatGPT 套餐",
          "en-US": "CR BYOK · ChatGPT plan usage",
          "pt-BR": "CR BYOK · Uso do plano do ChatGPT",
        },
      };
    },
  }],
});
