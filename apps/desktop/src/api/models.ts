import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import type {
  CredentialMutation,
  DiscoveredModels,
  ModelConnectivityResult,
  Model as ContractModel,
  ModelInput as ContractModelInput,
  ModelType,
} from "./generated";
import { topicOf } from "./generated";
import { apiKeys, topicKey } from "./keys";

export type Model = ContractModel;
export type ModelTypeName = ModelType;

/**
 * Editing shape used by the model editor.
 *
 * It matches the v1 form fields (`api_key`, `clear_credential`) so the editor
 * does not carry credential state; [`toContractInput`] converts it to the
 * explicit `keep | replace(value) | clear` mutation the v2 contract requires.
 */
export type ModelInput = Omit<ContractModel, "id" | "created_at_ms" | "updated_at_ms" | "has_secret"> & {
  api_key?: string;
  clear_credential?: boolean;
};

export function toContractInput(input: ModelInput): ContractModelInput {
  const { api_key, clear_credential, ...rest } = input;
  const value = api_key?.trim() ?? "";
  const credential: CredentialMutation = clear_credential
    ? { action: "clear" }
    : value
      ? { action: "replace", value }
      : { action: "keep" };
  return { ...rest, credential };
}

export function useModels() {
  const scope = useApiScope();
  return useQuery({
    queryKey: apiKeys.models(scope),
    queryFn: () => controlApi.modelsList(),
  });
}

/** Current list plus the revision every guarded mutation needs. */
export function useModelCatalog() {
  const query = useModels();
  return {
    ...query,
    models: query.data?.items ?? [],
    revision: query.data?.revision ?? "",
  };
}

function useInvalidateModels() {
  const scope = useApiScope();
  const client = useQueryClient();
  return () => client.invalidateQueries({ queryKey: topicKey(scope, topicOf("modelsCreate")) });
}

export function useCreateModels() {
  const invalidate = useInvalidateModels();
  return useMutation({
    // Mutation variables carry the plaintext credential until the request
    // settles. Discard them immediately instead of keeping them in the
    // mutation cache for its default five minutes.
    gcTime: 0,
    mutationFn: (models: ModelInput[]) =>
      controlApi.modelsCreate({ models: models.map(toContractInput) }),
    onSuccess: () => invalidate(),
  });
}

export function useUpdateModel() {
  const invalidate = useInvalidateModels();
  return useMutation({
    gcTime: 0,
    mutationFn: ({ id, revision, model }: { id: string; revision: string; model: ModelInput }) =>
      controlApi.modelsUpdate(id, revision, toContractInput(model)),
    onSuccess: () => invalidate(),
  });
}

export function useDeleteModel() {
  const invalidate = useInvalidateModels();
  return useMutation({
    mutationFn: ({ id, revision }: { id: string; revision: string }) =>
      controlApi.modelsDelete(id, revision),
    onSuccess: () => invalidate(),
  });
}

export function useReorderModels() {
  const invalidate = useInvalidateModels();
  return useMutation({
    mutationFn: ({ ids, revision }: { ids: string[]; revision: string }) =>
      controlApi.modelsReorder({ model_ids: ids, revision }),
    onSuccess: () => invalidate(),
  });
}

export function useDiscoverModels() {
  return useMutation<DiscoveredModels, Error, { type: ModelType; base_url: string; api_key: string; custom_headers_enabled: boolean; custom_headers: Record<string, string> }>({
    // The one-shot credential must not outlive the request in the mutation
    // cache; discovery persists nothing on the server either.
    gcTime: 0,
    mutationFn: (input) => controlApi.modelsDiscover(input),
  });
}

export function useModelTest() {
  return useMutation<ModelConnectivityResult, Error, { id: string; testId: string; signal?: AbortSignal }>({
    mutationFn: ({ id, testId, signal }) => controlApi.modelsTest(id, testId, { signal }),
  });
}

export function useCancelModelTest() {
  return useMutation<void, Error, { modelId: string; testId: string }>({
    mutationFn: ({ modelId, testId }) => controlApi.modelsTestCancel(modelId, testId),
  });
}
