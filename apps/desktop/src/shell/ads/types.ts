export const AdActionType = {
  OpenBrowser: "open_browser",
} as const;

export type AdAction = {
  type: typeof AdActionType.OpenBrowser;
  url: string;
};

export type AdKind = "promotion" | "announcement";

export type AdSlot = {
  id: string;
  kind?: AdKind;
  enabled: boolean;
  placement: "menu";
  priority?: number;
  dismissible?: boolean;
  target: {
    title: string;
    description: string;
    imageUrl?: string;
  };
  content: {
    title: string;
    description: string;
    imageUrl?: string;
    details?: Array<{
      label: string;
      value: string;
    }>;
    button?: {
      label: string;
      action: AdAction;
    } | null;
  };
};

export type AdRuntime = {
  slots: AdSlot[];
};
