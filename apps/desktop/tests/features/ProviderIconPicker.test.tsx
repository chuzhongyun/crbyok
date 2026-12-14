import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ProviderIconCard } from "../../src/features/providers/ProviderIconPicker";

const mocks = vi.hoisted(() => ({
  providersFetchFavicon: vi.fn(),
  message: vi.fn(),
}));

vi.mock("../../src/api/client", () => ({
  controlApi: {
    providersFetchFavicon: mocks.providersFetchFavicon,
  },
}));

vi.mock("../../src/api/providers", () => ({
  useFetchProviderFavicon: () => ({
    mutateAsync: (baseUrl: string) => mocks.providersFetchFavicon({ base_url: baseUrl }),
    isPending: false,
  }),
}));

vi.mock("../../src/ui/message", () => ({
  useMessage: () => mocks.message,
}));

beforeEach(() => {
  mocks.providersFetchFavicon.mockReset();
  mocks.message.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("ProviderIconCard auto favicon fetch", () => {
  it("automatically fetches the favicon from baseUrl when creating a new provider", async () => {
    mocks.providersFetchFavicon.mockResolvedValue({ icon: "data:image/png;base64,abc" });
    const onChange = vi.fn();

    render(
      <ProviderIconCard
        autoFetchKey="__new__"
        icon=""
        baseUrl="https://relay.example.com/v1/responses"
        name="My Relay"
        onChange={onChange}
      />,
    );

    await waitFor(
      () => {
        expect(mocks.providersFetchFavicon).toHaveBeenCalledWith({
          base_url: "https://relay.example.com",
        });
      },
      { timeout: 2000 },
    );
    await waitFor(() => {
      expect(onChange).toHaveBeenCalledWith("data:image/png;base64,abc");
    });
  });

  it("does not overwrite an existing provider icon or dirty on initial open", async () => {
    mocks.providersFetchFavicon.mockResolvedValue({ icon: "data:image/png;base64,xyz" });
    const onChange = vi.fn();

    const { rerender } = render(
      <ProviderIconCard
        autoFetchKey="provider-1"
        icon=""
        baseUrl="https://old.example.com"
        name="Existing"
        onChange={onChange}
      />,
    );

    await new Promise((resolve) => setTimeout(resolve, 750));
    expect(mocks.providersFetchFavicon).not.toHaveBeenCalled();

    // Changing the URL to a new host triggers auto-fetch when icon is still empty.
    rerender(
      <ProviderIconCard
        autoFetchKey="provider-1"
        icon=""
        baseUrl="https://new.example.com/v1"
        name="Existing"
        onChange={onChange}
      />,
    );

    await waitFor(
      () => {
        expect(mocks.providersFetchFavicon).toHaveBeenCalledWith({
          base_url: "https://new.example.com",
        });
      },
      { timeout: 2000 },
    );
    await waitFor(() => {
      expect(onChange).toHaveBeenCalledWith("data:image/png;base64,xyz");
    });
  });
});
