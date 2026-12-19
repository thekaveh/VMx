import { hashKey, type QueryClient } from "@tanstack/query-core";
import {
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVMBase,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "@thekaveh/vmx";

export interface Note {
  readonly id: string;
  readonly title: string;
}

export interface NotesApi {
  fetchNote(id: string, signal: AbortSignal): Promise<Note>;
}

/**
 * The loader reads through a shared TanStack Query cache. The cache decides
 * freshness, retries and request sharing; the resource shows the state.
 */
export class NoteVM extends ComponentVMBase {
  readonly resource: AsyncResourceVM<Note>;

  constructor(
    client: QueryClient,
    api: NotesApi,
    id: string,
    hub: IMessageHub,
    dispatcher: IDispatcher,
  ) {
    super({ name: `note:${id}`, hub, dispatcher });
    const queryKey = ["note", id];
    this.resource = this.own(
      new AsyncResourceVM<Note>({
        name: `note:${id}:resource`,
        hub,
        dispatcher,
        // The value belongs to the cache, so the resource has no cleanupValue.
        loader: () =>
          client.fetchQuery({
            queryKey,
            queryFn: ({ signal }) => api.fetchNote(id, signal),
            staleTime: 30_000,
          }),
      }),
    );
    // An invalidation of this key reloads a resource that has started.
    const hash = hashKey(queryKey);
    this.own(
      client.getQueryCache().subscribe((event) => {
        if (
          event.type === "updated" &&
          event.action.type === "invalidate" &&
          event.query.queryHash === hash &&
          this.resource.state.status !== AsyncResourceStatus.Idle
        ) {
          void this.resource.reload();
        }
      }),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }
}
