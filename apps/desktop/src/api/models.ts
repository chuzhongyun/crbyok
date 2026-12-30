import { useMutation, useQuery } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import type {
  ModelConnectivityResult,
  Model as ContractModel,
} from "./generated";
import { apiKeys } from "./keys";

export type Model = ContractModel;

export function useModels(enabled = true) {
  const scope = useApiScope();
  return useQuery({
    enabled,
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
