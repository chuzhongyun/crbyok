import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { AnnouncementModal, FloatingCard } from "../../src/shell/notices/NoticeDialogs";
import { NoticeSidebar } from "../../src/shell/notices/NoticeSidebar";
import { isAnnouncementActive, noticeFingerprint } from "../../src/shell/notices/state";
import type { AnnouncementItem, PromotionItem } from "../../src/shell/notices/types";

const sampleAnnouncement: AnnouncementItem = {
  id: "notice-1",
  version: "1",
  enabled: true,
  display: "modal",
  keepInSidebar: true,
  priority: 100,
  dismissible: false,
  target: { title: "重要公告", description: "仅测试展示" },
  content: {
    title: "系统升级公告",
    description: "请及时查看更新内容。",
    details: [{ label: "说明", value: "本次更新分离了公告与推广。" }],
    buttons: [
      { label: "加入交流群", action: { type: "open_browser", url: "https://example.com/group" } },
      { label: "访问 GitHub", action: { type: "open_browser", url: "https://github.com/chuzhongyun/crbyok" } },
    ],
  },
};

const samplePromotion: PromotionItem = {
  id: "promo-1",
  enabled: true,
  placement: "menu",
  priority: 10,
  dismissible: true,
  target: { title: "合作推广", description: "可关闭推广" },
  content: {
    title: "推广详情",
    description: "推广说明",
    buttons: [
      { label: "查看详情", action: { type: "open_browser", url: "https://example.com/a" } },
      { label: "立即体验", action: { type: "open_browser", url: "https://example.com/b" } },
    ],
  },
};

describe("notices separation", () => {
  it("renders separate announcement and promotion sections and respects dismissible", () => {
    const onOpen = vi.fn();
    const onDismiss = vi.fn();
    const triggerRef = { current: null };

    render(
      <NoticeSidebar
        announcements={[sampleAnnouncement]}
        promotions={[samplePromotion]}
        readMap={{}}
        triggerRef={triggerRef}
        onOpen={onOpen}
        onDismiss={onDismiss}
      />,
    );

    expect(screen.queryByRole("region", { name: "公告" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /公告与推广.*未读/ }));
    expect(screen.getByRole("region", { name: "公告" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "推广" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /不再显示公告/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /不再显示广告/ })).toBeInTheDocument();
  });

  it("renders modal announcement and hides permanent dismiss when dismissible is false", () => {
    const onAcknowledge = vi.fn();
    const onDismiss = vi.fn();
    const onAction = vi.fn();

    render(
      <AnnouncementModal
        announcement={sampleAnnouncement}
        onAcknowledge={onAcknowledge}
        onDismiss={onDismiss}
        onAction={onAction}
      />,
    );

    expect(screen.getByText("公告")).toBeInTheDocument();
    expect(screen.getByText("仅测试展示")).toBeInTheDocument();
    expect(screen.getByText("系统升级公告")).toBeInTheDocument();
    expect(screen.getByText("本次更新分离了公告与推广。")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "不再显示" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "加入交流群" }));
    fireEvent.click(screen.getByRole("button", { name: "访问 GitHub" }));
    expect(onAction).toHaveBeenNthCalledWith(1, { type: "open_browser", url: "https://example.com/group" });
    expect(onAction).toHaveBeenNthCalledWith(2, { type: "open_browser", url: "https://github.com/chuzhongyun/crbyok" });

    fireEvent.click(screen.getByRole("button", { name: "我知道了" }));
    expect(onAcknowledge).toHaveBeenCalledWith(sampleAnnouncement);
  });

  it("renders multiple action buttons on floating promotion cards", () => {
    const onClose = vi.fn();
    const onAction = vi.fn();

    render(
      <FloatingCard
        notice={{ kind: "promotion", item: samplePromotion }}
        trigger={null}
        onClose={onClose}
        onAction={onAction}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "立即体验" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onAction).toHaveBeenCalledWith({ type: "open_browser", url: "https://example.com/b" });
  });

  it("changes content fingerprint when text, version, or validity window changes under the same id", () => {
    const first = noticeFingerprint({ kind: "announcement", item: sampleAnnouncement });
    const updatedText = noticeFingerprint({
      kind: "announcement",
      item: {
        ...sampleAnnouncement,
        content: { ...sampleAnnouncement.content, description: "内容已更新。" },
      },
    });
    const updatedVersion = noticeFingerprint({
      kind: "announcement",
      item: {
        ...sampleAnnouncement,
        version: "2",
      },
    });
    const updatedWindow = noticeFingerprint({
      kind: "announcement",
      item: {
        ...sampleAnnouncement,
        startsAt: "2026-12-13T10:00:00Z",
        expiresAt: "2026-12-14T10:00:00Z",
      },
    });
    expect(first).not.toBe(updatedText);
    expect(first).not.toBe(updatedVersion);
    expect(first).not.toBe(updatedWindow);
  });

  it("evaluates announcement validity windows as half-open [startsAt, expiresAt)", () => {
    const windowed: AnnouncementItem = {
      ...sampleAnnouncement,
      startsAt: "2026-12-13T10:00:00Z",
      expiresAt: "2026-12-13T12:00:00Z",
    };

    expect(isAnnouncementActive(sampleAnnouncement, Date.parse("2026-12-13T09:00:00Z"))).toBe(true);
    expect(isAnnouncementActive(windowed, Date.parse("2026-12-13T09:59:59Z"))).toBe(false);
    expect(isAnnouncementActive(windowed, Date.parse("2026-12-13T10:00:00Z"))).toBe(true);
    expect(isAnnouncementActive(windowed, Date.parse("2026-12-13T11:59:59Z"))).toBe(true);
    expect(isAnnouncementActive(windowed, Date.parse("2026-12-13T12:00:00Z"))).toBe(false);
    expect(
      isAnnouncementActive({ ...sampleAnnouncement, startsAt: "invalid-date" }, Date.now()),
    ).toBe(false);
  });
});
