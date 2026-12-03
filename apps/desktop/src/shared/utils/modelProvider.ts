import type { Model } from "../../api/generated";

export function providerDomain(baseUrl: string): string {
  const value = baseUrl.trim();
  try {
    return new URL(value).hostname.toLowerCase() || value;
  } catch {
    try {
      return new URL(`https://${value}`).hostname.toLowerCase() || value;
    } catch {
      return value;
    }
  }
}

export function modelProviderName(
  model: Pick<Model, "base_url"> & { group_name?: string | null },
): string {
  const configuredName = model.group_name?.trim();
  if (configuredName) return configuredName;
  return providerDomain(model.base_url);
}
