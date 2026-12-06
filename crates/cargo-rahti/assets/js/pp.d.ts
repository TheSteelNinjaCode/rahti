// PulsePoint v2 — type declarations for an application's own JavaScript.
// Generated from the runtime's declarations; do not edit.
//
// In a module under public/js/, start the file with `// @ts-check` and the
// global `pp` and the `PulsePoint` types are checked against the runtime:
//
//   /** @param {PulsePoint.RuntimeSocketHandle} socket */
//   function listen(socket) { socket.send({ type: "hello" }); }

declare namespace PulsePoint {
  export interface RefObject<T = any> {
      current: T | null;
  }
  export interface PortalInfo {
      sourceParent: Element | null;
  }
  export const PP_CONTEXT_TYPE: unique symbol;
  export type ContextProviderProps<T = any> = {
      value: T;
      children?: unknown;
  };
  export type ContextProvider<T = any> = (props: ContextProviderProps<T>) => unknown;
  export interface PPContext<T = any> {
      readonly $$typeof: symbol;
      readonly defaultValue: T;
      displayName?: string;
      Provider: ContextProvider<T>;
  }
  export type ContextToken<T = any> = PPContext<T>;
  type ContextProvisionDispatcher = <T>(context: ContextToken<T>, value: T) => void;
  /**
   * Install a context-provision dispatcher for the duration of a component's
   * script evaluation and return the previous one, which the caller MUST
   * restore in a `finally`. The swap pair brackets the script call exactly as a
   * closure-wrapping form would, including nested renders, without allocating
   * per render.
   */
  export function swapContextProvisionDispatcher(dispatcher: ContextProvisionDispatcher | null): ContextProvisionDispatcher | null;
  export function createContext<T>(defaultValue: T): PPContext<T>;
  type StateSetter<T> = (updater: T | ((prev: T) => T)) => void;
  /**
   * `pp.state`. A state's type is its initial value's, with one exception: an
   * empty start — nothing, `null`, `undefined`, `[]` or `{}` — says nothing
   * about what the state will hold, so it is not read as "holds null forever".
   * JavaScript cannot write `pp.state<User | null>(null)`; there such a state is
   * open, and a JSDoc `@type {User | null}` cast on the initial value closes
   * it. TypeScript passes the type argument, which skips the empty-start
   * overloads.
   *
   * The same holds one level down: in `pp.state({ rows: [], picked: null })`
   * the fields `rows` and `picked` are open, and `total: 0` beside them is
   * still a number (see {@link OpenState}).
   */
  export type StateHook = {
      <T = any>(): [T | undefined, StateSetter<T | undefined>];
      (initial: null | undefined): [any, StateSetter<any>];
      (initial: never[]): [any[], StateSetter<any[]>];
      (initial: Record<string, never>): [Record<string, any>, StateSetter<Record<string, any>>];
      <T>(initial: () => T): [OpenState<T>, StateSetter<OpenState<T>>];
      <T>(initial: T): [OpenState<T>, StateSetter<OpenState<T>>];
  };
  type IsAny<T> = 0 extends 1 & T ? true : false;
  /** A field that starts empty, `[]` or `null`, opened; any other, itself. */
  type OpenField<T> = IsAny<T> extends true ? T : [T] extends [never[]] ? any[] : [T] extends [null | undefined] ? any : T;
  type HasEmptyField<T> = true extends {
      [K in keyof T]: IsAny<T[K]> extends true ? false : [T[K]] extends [never[]] ? true : [T[K]] extends [null | undefined] ? true : false;
  }[keyof T] ? true : false;
  /**
   * An object whose fields start empty, with those fields open. A value with
   * no such field — every declared type, a list, a function, a class instance
   * — is itself, under its own name.
   */
  export type OpenState<T> = T extends object ? T extends ((...args: any[]) => any) | readonly unknown[] ? T : HasEmptyField<T> extends true ? {
      [K in keyof T]: OpenField<T[K]>;
  } : T : T;
  export type ReducerHook = {
      <S, A>(reducer: (state: S, action: A) => S, initial: S): [S, (action: A) => void];
      <S, A, I>(reducer: (state: S, action: A) => S, initialArg: I, init: (arg: I) => S): [S, (action: A) => void];
  };
  export type OptimisticHook = {
      <S>(passthrough: S): [S, (action: S) => void];
      <S, A>(passthrough: S, reducer: (state: S, action: A) => S): [S, (action: A) => void];
  };
  /** A ref that starts from a value holds one: nothing sets it to `null`. */
  export interface ValueRef<T> {
      current: T;
  }
  /**
   * `pp.ref`. `pp.ref(null)` is the element or handle a later render attaches,
   * so an empty start is open rather than "null forever". A ref that starts
   * from a value — `pp.ref(0)`, `pp.ref({ timer: 0 })` — is that value's type
   * and is never `null`. A type argument or a JSDoc cast names what an empty
   * ref will hold, and such a ref may be `null`.
   */
  export type RefHook = {
      (initialValue?: null): RefObject<any>;
      <T>(initialValue?: null): RefObject<T>;
      <T>(initialValue: T): ValueRef<OpenState<T>>;
  };
  export type ComponentHooksAPI<Props extends Record<string, any> = Record<string, any>> = {
      state: StateHook;
      effect(cb: () => void | (() => void), deps?: any[]): void;
      layoutEffect(cb: () => void | (() => void), deps?: any[]): void;
      ref: RefHook;
      memo<T>(factory: () => T, deps?: any[]): T;
      callback<T extends (...args: any[]) => any>(cb: T, deps?: any[]): T;
      /** A stable function that always runs the latest render's version. */
      event<T extends (...args: any[]) => any>(cb: T): T;
      reducer: ReducerHook;
      context<T>(context: PPContext<T>): T;
      portal<T extends HTMLElement>(ref: RefObject<T>, target?: Element | null): PortalInfo;
      id(): string;
      /**
       * What was thrown, or `null`. Open like a caught value: `error?.message`
       * reads without a guard.
       */
      errorBoundary(): [any, () => void];
      syncExternalStore<T>(subscribe: (onStoreChange: () => void) => (() => void) | void, getSnapshot: () => T): T;
      imperativeHandle<T>(ref: RefObject<T> | ((instance: T | null) => void) | null | undefined, createHandle: () => T, deps?: any[]): void;
      transition(): [boolean, (scope: () => void | Promise<unknown>) => void];
      deferredValue<T>(value: T, initialValue?: T): T;
      optimistic: OptimisticHook;
      props: Props;
  };
  export type RuntimeRpcOptions = {
      /** Replace this component's previous call of the same function. */
      abortPrevious?: boolean;
      /** Stop the call; it then resolves `{ cancelled: true }`. */
      signal?: AbortSignal;
      url?: string;
      csrfUrl?: string;
      credentials?: RequestCredentials;
      onStream?: (chunk: any) => void;
      onStreamError?: (error: any) => void;
      onStreamComplete?: () => void;
      onUploadProgress?: (info: {
          loaded: number;
          total: number | null;
          percent: number | null;
      }) => void;
      onUploadComplete?: () => void;
  };
  export type RuntimeSocketOptions<Receive = any> = {
      url?: string;
      onOpen?: (info: {
          reconnected: boolean;
      }) => void;
      onMessage?: (message: Receive) => void;
      onError?: (error: Error) => void;
      onClose?: (info: {
          code: number;
          reason: string;
          wasClean: boolean;
          willReconnect: boolean;
      }) => void;
      onReconnecting?: (info: {
          attempt: number;
          delay: number;
      }) => void;
      reconnect?: boolean;
      reconnectDelay?: number;
      reconnectDelayMax?: number;
      maxReconnectAttempts?: number;
      heartbeatInterval?: number;
      heartbeatTimeout?: number;
  };
  export type RuntimeSocketHandle<Send = any> = {
      send: (value: Send) => boolean;
      close: (code?: number, reason?: string) => void;
      readonly readyState: number;
  };
  export type RuntimePerfPhaseSample = {
      count: number;
      totalMs: number;
      maxMs: number;
  };
  export type RuntimePerfEntry = {
      renderCount: number;
      phases: Record<string, RuntimePerfPhaseSample>;
  };
  /**
   * What one server function takes and answers: the object `pp.rpc` posts, and
   * the JSON it resolves to. A server framework generates one map of these per
   * page from its own function signatures, as a type alias —
   * `{ rename: { payload: { id: number; name: string }; response: User } }` —
   * and hands it to {@link ComponentRuntime}. With no map, a call is unchecked.
   */
  export type RpcContract = {
      payload: Record<string, any>;
      response: unknown;
  };
  export type RpcContracts = Record<string, RpcContract>;
  /**
   * One server socket: the arguments frame `pp.socket` opens with, what
   * `handle.send` may send, and what `onMessage` receives.
   */
  export type SocketContract = {
      args: Record<string, any>;
      send: unknown;
      receive: unknown;
  };
  export type SocketContracts = Record<string, SocketContract>;
  /**
   * What a call made with `abortPrevious` or `signal` resolves to when it was
   * stopped: replaced by a later `abortPrevious` call, aborted through
   * `signal`, or cut off because its component was destroyed.
   */
  export type RpcCancelled = {
      readonly cancelled: true;
  };
  /**
   * A cancellable call's response, typed so that `result?.cancelled` is one
   * guard for every response shape — object, array, string or number.
   */
  type RpcAnswer<Response> = unknown extends Response ? Response : Response extends null | undefined ? Response : Response & {
      readonly cancelled?: undefined;
  };
  /**
   * The error a failed `pp.rpc` rejects with. `message` is the server's error
   * text; `errors` holds a validation failure's field messages,
   * `{ email: ["..."] }`.
   */
  export interface RuntimeRpcError extends Error {
      readonly status: number;
      readonly errors: Record<string, string[]>;
      readonly requestId: string | null;
      readonly body: any;
  }
  /** The registry a server compiles ahead of time; see `pp.registerClient`. */
  export type RuntimeClientRegistry = {
      expressions?: Record<string, (scope: Record<string, any>) => any>;
      handlers?: Record<string, (this: unknown, scope: Record<string, any>, event: unknown) => any>;
      scripts?: Record<string, (pp: any, server: readonly any[]) => Record<string, any>>;
  };
  /**
   * A payload is checked against the function's contract unless only the
   * server can check it: a `FormData`, or a map with no known keys —
   * `Object.fromEntries(new FormData(form))`, a value the script cannot
   * describe.
   */
  type RpcPayload<Data, Payload> = Data extends FormData ? FormData : string extends keyof Data ? Data : Payload;
  type AbortingRpcOptions = true | (RuntimeRpcOptions & {
      abortPrevious: true;
  }) | (RuntimeRpcOptions & {
      signal: AbortSignal;
  });
  type UntypedRpc = <T = any>(functionName: string, data?: Record<string, any> | FormData, optionsOrAbort?: boolean | RuntimeRpcOptions) => Promise<T | void>;
  type TypedRpc<Rpcs extends RpcContracts> = {
      <Name extends keyof Rpcs & string, Data>(functionName: Name, data: RpcPayload<Data, Rpcs[Name]["payload"]>, optionsOrAbort: AbortingRpcOptions): Promise<RpcAnswer<Rpcs[Name]["response"]> | RpcCancelled>;
      <Name extends keyof Rpcs & string, Data>(functionName: Name, ...rest: {} extends Rpcs[Name]["payload"] ? [
          data?: RpcPayload<Data, Rpcs[Name]["payload"]>,
          optionsOrAbort?: false | RuntimeRpcOptions
      ] : [
          data: RpcPayload<Data, Rpcs[Name]["payload"]>,
          optionsOrAbort?: false | RuntimeRpcOptions
      ]): Promise<Rpcs[Name]["response"]>;
  };
  /** `pp.rpc`: checked against `Rpcs` when the page has a map of contracts. */
  export type RpcFunction<Rpcs extends RpcContracts = RpcContracts> = string extends keyof Rpcs ? UntypedRpc : TypedRpc<Rpcs>;
  type UntypedSocket = (functionName: string, args?: Record<string, any>, options?: RuntimeSocketOptions) => RuntimeSocketHandle;
  type TypedSocket<Sockets extends SocketContracts> = <Name extends keyof Sockets & string>(functionName: Name, ...rest: {} extends Sockets[Name]["args"] ? [
      args?: Sockets[Name]["args"],
      options?: RuntimeSocketOptions<Sockets[Name]["receive"]>
  ] : [
      args: Sockets[Name]["args"],
      options?: RuntimeSocketOptions<Sockets[Name]["receive"]>
  ]) => RuntimeSocketHandle<Sockets[Name]["send"]>;
  /** `pp.socket`: checked against `Sockets` when the page has a map of contracts. */
  export type SocketFunction<Sockets extends SocketContracts = SocketContracts> = string extends keyof Sockets ? UntypedSocket : TypedSocket<Sockets>;
  export type RuntimeUtilityAPI<Rpcs extends RpcContracts = RpcContracts, Sockets extends SocketContracts = SocketContracts> = {
      createContext<T>(defaultValue: T): PPContext<T>;
      mount(): void;
      redirect(url: string): Promise<void>;
      registerClient(registry: RuntimeClientRegistry): void;
      rpc: RpcFunction<Rpcs>;
      socket: SocketFunction<Sockets>;
      enablePerf(): void;
      disablePerf(): void;
      getPerfStats(): Record<string, RuntimePerfEntry>;
      resetPerfStats(): void;
  };
  /**
   * The `pp` a component's own script receives: the hooks and the page-level
   * runtime, and nothing else — a member this type does not name does not exist.
   */
  export type ComponentRuntime<Props extends Record<string, any> = Record<string, any>, Rpcs extends RpcContracts = RpcContracts, Sockets extends SocketContracts = SocketContracts> = ComponentHooksAPI<Props> & RuntimeUtilityAPI<Rpcs, Sockets>;

}

/**
 * The page-level runtime: rpc, sockets, navigation. Hooks such as
 * `pp.state` belong to a component's own `<script>`, not to a module.
 */
declare var pp: PulsePoint.RuntimeUtilityAPI;

interface Window {
  pp: PulsePoint.RuntimeUtilityAPI;
}
