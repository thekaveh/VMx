const NODE_ENV = typeof process === "undefined" ? undefined : process.env.NODE_ENV;

/**
 * @internal The Node default of the development diagnostics: on when `NODE_ENV` is `development` or `test`.
 * `MessageHub` takes it when its option is absent. The reactive graph takes it for a hub that is not a `MessageHub`
 * and for a drain without an owner (R19.11).
 */
export const NODE_DEVELOPMENT_DIAGNOSTICS = NODE_ENV === "development" || NODE_ENV === "test";
