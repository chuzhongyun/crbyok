export const NoticeActionType = {
  OpenBrowser: "open_browser",
} as const;

export type NoticeAction = {
  type: typeof NoticeActionType.OpenBrowser;
  url: string;
};

export type NoticeDetail = {
  label: string;
  value: string;
};

export type NoticeButton = {
  label: string;
  action: NoticeAction;
};

export type NoticeTarget = {
  title: string;
  description: string;
  imageUrl?: string;
};

export type NoticeContent = {
  title: string;
  description: string;
  imageUrl?: string;
  details?: NoticeDetail[];
  buttons?: NoticeButton[];
};

export type AnnouncementDisplay = "card" | "modal";

export type AnnouncementItem = {
  id: string;
  version: string;
  enabled: boolean;
  display?: AnnouncementDisplay;
  keepInSidebar?: boolean;
  priority?: number;
  dismissible?: boolean;
  target: NoticeTarget;
  startsAt?: string;
  expiresAt?: string;
  content: NoticeContent;
};

export type PromotionItem = {
  id: string;
  enabled: boolean;
  placement: "menu";
  priority?: number;
  dismissible?: boolean;
  target: NoticeTarget;
  content: NoticeContent;
};

export type NoticesRuntime = {
  announcements: AnnouncementItem[];
  promotions: PromotionItem[];
};

export type SidebarNotice =
  | { kind: "announcement"; item: AnnouncementItem }
  | { kind: "promotion"; item: PromotionItem };
