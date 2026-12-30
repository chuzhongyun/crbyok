import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import type {
  CredentialMutation,
  Provider as ContractProvider,
  ProviderInput as ContractProviderInput,
  ProviderModel as ContractProviderModel,
  ProviderModelInput,
  ProviderModelUpdateInput,
} from "./generated";
import { topicOf } from "./generated";
import { apiKeys, topicKey } from "./keys";

export type Provider = ContractProvider;
export type ProviderModel = ContractProviderModel;

export type ProviderFormInput = Omit<ContractProviderInput, "credential"> & {
  api_key?: string;
  clear_credential?: boolean;
};

export function toContractProviderInput(input: ProviderFormInput): ContractProviderInput {
  const { api_key, clear_credential, ...rest } = input;
  const value = api_key?.trim() ?? "";
  const credential: CredentialMutation = clear_credential
    ? { action: "clear" }
    : value
      ? { action: "replace", value }
      : { action: "keep" };
  return { ...rest, credential };
}

export function useProviders() {
  const scope = useApiScope();
  return useQuery({
    queryKey: apiKeys.providers(scope),
    queryFn: () => controlApi.providersList(),
  });
}

export function useProviderCatalog() {
  const query = useProviders();
  return {
    ...query,
    providers: query.data?.items ?? [],
    revision: query.data?.revision ?? "",
  };
}

function useInvalidateProviders() {
  const scope = useApiScope();
  const client = useQueryClient();
  return () => Promise.all([
    client.invalidateQueries({ queryKey: topicKey(scope, topicOf("providersCreate")) }),
    client.invalidateQueries({ queryKey: apiKeys.settings(scope, "image-generation") }),
  ]);
}

export function useCreateProvider() {
  const invalidate = useInvalidateProviders();
  return useMutation({
    gcTime: 0,
    mutationFn: (provider: ProviderFormInput) =>
      controlApi.providersCreate(toContractProviderInput(provider)),
    onSuccess: () => invalidate(),
  });
}

export function useImportMagpie() {
  const invalidate = useInvalidateProviders();
  return useMutation({
    gcTime: 0,
    mutationFn: () => controlApi.providersImportMagpie(),
    onSuccess: () => invalidate(),
  });
}

export function useUpdateProvider() {
  const invalidate = useInvalidateProviders();
  return useMutation({
    gcTime: 0,
    mutationFn: ({ id, revision, provider }: { id: string; revision: string; provider: ProviderFormInput }) =>
      controlApi.providersUpdate(id, revision, toContractProviderInput(provider)),
    onSuccess: () => invalidate(),
  });
}

export function useDeleteProvider() {
  const invalidate = useInvalidateProviders();
  return useMutation({
    mutationFn: ({ id, revision }: { id: string; revision: string }) =>
      controlApi.providersDelete(id, revision),
    onSuccess: () => invalidate(),
  });
}

export function useDiscoverProviderModels() {
  const invalidate = useInvalidateProviders();
  return useMutation({
    mutationFn: (id: string) => controlApi.providersDiscover(id),
    onSuccess: () => invalidate(),
  });
}

export function useFetchProviderFavicon() {
  return useMutation({
    mutationFn: (baseUrl: string) => controlApi.providersFetchFavicon({ base_url: baseUrl }),
  });
}

export function useSyncProviderModels() {
  const invalidate = useInvalidateProviders();
  return useMutation({
    mutationFn: ({ id, revision, models }: { id: string; revision: string; models: ProviderModelInput[] }) =>
      controlApi.providersSyncModels(id, revision, { models }),
    onSuccess: () => invalidate(),
  });
}

export function useUpdateProviderModel() {
  const invalidate = useInvalidateProviders();
  return useMutation({
    mutationFn: ({
      providerId,
      modelId,
      revision,
      input,
    }: {
      providerId: string;
      modelId: string;
      revision: string;
      input: ProviderModelUpdateInput;
    }) => controlApi.providersUpdateModel(providerId, modelId, revision, input),
    onSuccess: () => invalidate(),
  });
}
