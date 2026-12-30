import { readFileSync } from "node:fs";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { verifyTestInstance } from "./verifiedScope";
import { AboutSettingsSection } from "../../src/features/settings/AboutSettingsSection";
import { MessageProvider } from "../../src/ui/MessageProvider";

const VerifiedScope = verifyTestInstance("test-about");

const openExternalMock = vi.fn<(_url: string) => Promise<void>>();

vi.mock("../../src/api/client", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../src/api/client")>();
  return {
    ...actual,
    openExternalUrl: (url: string) => openExternalMock(url),
  };
});

vi.mock("../../src/app/native/appLifecycle", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../src/app/native/appLifecycle")>();
  return {
    ...actual,
    hasNativeAppLifecycle: () => true,
    currentAppVersion: async () => "2.0.5",
  };
});

function renderAbout(aboutPayload: unknown = null) {
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.includes("/api/v2/about")) {
      return new Response(JSON.stringify(aboutPayload), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }
    return new Response("{}", { status: 404 });
  });
  vi.stubGlobal("fetch", fetchMock);

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return {
    fetchMock,
    ...render(
      <QueryClientProvider client={client}>
        <VerifiedScope>
          <AboutSettingsSection />
          <MessageProvider />
        </VerifiedScope>
      </QueryClientProvider>,
    ),
  };
}

describe("AboutSettingsSection", () => {
  beforeEach(() => {
    openExternalMock.mockReset().mockResolvedValue(undefined);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("renders version, check-update button, and local website/GitHub links", async () => {
    renderAbout(null);

    expect(await screen.findByText(/2\.0\.5/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "检查更新" })).toBeInTheDocument();
    expect(screen.getByText("官方网站")).toBeInTheDocument();
    expect(screen.getByText("GitHub")).toBeInTheDocument();
    expect(screen.getByText("QQ 交流群")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "访问官网" }));
    await waitFor(() => {
      expect(openExternalMock).toHaveBeenCalledWith("https://crbyok.cznova.com/");
    });

    fireEvent.click(screen.getByRole("button", { name: "打开仓库" }));
    await waitFor(() => {
      expect(openExternalMock).toHaveBeenCalledWith("https://github.com/chuzhongyun/crbyok");
    });

    fireEvent.click(screen.getByRole("button", { name: "加入 Q 群" }));
    await waitFor(() => {
      expect(openExternalMock).toHaveBeenCalledWith("https://qm.qq.com/q/iUWS4FLR2U");
    });
  });

  it.each(["LICENSE", "NOTICE"])("displays the complete local %s without opening a URL", async (name) => {
    renderAbout(null);
    await screen.findByText(/2\.0\.5/);
    fireEvent.click(screen.getByRole("button", { name }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog.querySelector("pre")?.textContent).toBe(readFileSync(`../../${name}`, "utf8"));
    expect(openExternalMock).not.toHaveBeenCalled();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("uses remote links when backend returns remote config", async () => {
    renderAbout({
      source: "remote",
      content: {
        schemaVersion: 1,
        links: [
          {
            id: "website",
            title: "CR BYOK 官网",
            description: "https://crbyok.cznova.com/",
            actionLabel: "立即访问",
            url: "https://crbyok.cznova.com/",
          },
          {
            id: "github",
            title: "GitHub",
            description: "https://github.com/chuzhongyun/crbyok",
            actionLabel: "打开仓库",
            url: "https://github.com/chuzhongyun/crbyok",
          },
        ],
      },
    });

    expect(await screen.findByText("CR BYOK 官网")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "立即访问" }));
    await waitFor(() => {
      expect(openExternalMock).toHaveBeenCalledWith("https://crbyok.cznova.com/");
    });
  });
});
