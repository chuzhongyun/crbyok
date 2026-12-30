/* tslint:disable */
/* eslint-disable */

export class AccountDevice {
    free(): void;
    [Symbol.dispose](): void;
    attempt(desktop: AccountDevice, id: Uint8Array, nonce: Uint8Array, generation: bigint, policy: bigint, expires_ms: bigint): BrowserAttempt;
    data_prologue(desktop: AccountDevice, connection: Uint8Array, policy: bigint, attempt: Uint8Array, grant: Uint8Array): Uint8Array;
    constructor(account: Uint8Array, epoch: bigint, root: Uint8Array, desktop: boolean, id: Uint8Array, noise: Uint8Array, signing: Uint8Array);
    prologue(desktop: AccountDevice, connection: Uint8Array, policy: bigint): Uint8Array;
    register_browser(file: Uint8Array, _private: Uint8Array, seed: Uint8Array): Uint8Array;
    respond(seed: Uint8Array, nonce: Uint8Array): Uint8Array;
    verify(proof: Uint8Array): boolean;
    verify_grant(desktop: AccountDevice, id: Uint8Array, proof: Uint8Array): boolean;
    verify_response(nonce: Uint8Array, proof: Uint8Array): boolean;
}

export class BrowserAttempt {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    code(): string;
    commitment(): Uint8Array;
    verify(approved: boolean, decision: Uint8Array): boolean;
}

export class WebHandshake {
    free(): void;
    [Symbol.dispose](): void;
    finish(expected_peer: Uint8Array): WebTransport;
    constructor(initiator: boolean, _private: Uint8Array, prologue: Uint8Array);
    peer(): Uint8Array;
    read(message: Uint8Array): Uint8Array;
    verification_code(): string;
    write(payload: Uint8Array): Uint8Array;
}

export class WebTransport {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    read(message: Uint8Array): Uint8Array;
    write(payload: Uint8Array): Uint8Array;
}

export function generate_identity(): Uint8Array;

export function signing_public(seed: Uint8Array): Uint8Array;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_accountdevice_free: (a: number, b: number) => void;
    readonly __wbg_browserattempt_free: (a: number, b: number) => void;
    readonly __wbg_webhandshake_free: (a: number, b: number) => void;
    readonly __wbg_webtransport_free: (a: number, b: number) => void;
    readonly accountdevice_attempt: (a: number, b: number, c: number, d: number, e: number, f: number, g: bigint, h: bigint, i: bigint) => [number, number, number];
    readonly accountdevice_data_prologue: (a: number, b: number, c: number, d: number, e: bigint, f: number, g: number, h: number, i: number) => [number, number, number, number];
    readonly accountdevice_new: (a: number, b: number, c: bigint, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number, number];
    readonly accountdevice_prologue: (a: number, b: number, c: number, d: number, e: bigint) => [number, number, number, number];
    readonly accountdevice_register_browser: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number, number];
    readonly accountdevice_respond: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly accountdevice_verify: (a: number, b: number, c: number) => number;
    readonly accountdevice_verify_grant: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly accountdevice_verify_response: (a: number, b: number, c: number, d: number, e: number) => number;
    readonly browserattempt_code: (a: number) => [number, number];
    readonly browserattempt_commitment: (a: number) => [number, number];
    readonly browserattempt_verify: (a: number, b: number, c: number, d: number) => number;
    readonly generate_identity: () => [number, number, number, number];
    readonly signing_public: (a: number, b: number) => [number, number, number, number];
    readonly webhandshake_finish: (a: number, b: number, c: number) => [number, number, number];
    readonly webhandshake_new: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly webhandshake_peer: (a: number) => [number, number, number, number];
    readonly webhandshake_read: (a: number, b: number, c: number) => [number, number, number, number];
    readonly webhandshake_verification_code: (a: number) => [number, number, number, number];
    readonly webhandshake_write: (a: number, b: number, c: number) => [number, number, number, number];
    readonly webtransport_read: (a: number, b: number, c: number) => [number, number, number, number];
    readonly webtransport_write: (a: number, b: number, c: number) => [number, number, number, number];
    readonly __wbindgen_exn_store: (a: number) => void;
    readonly __externref_table_alloc: () => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
