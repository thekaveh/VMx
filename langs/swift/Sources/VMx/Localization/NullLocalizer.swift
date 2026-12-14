/// Null variant: returns the key verbatim (LOC-002), ignoring any args.
public final class NullLocalizer: Localizer, Sendable {
    /// The shared instance (ADR-0348).
    public static let shared = NullLocalizer()
    @available(*, deprecated, renamed: "shared")
    public static let INSTANCE = shared
    public init() {}
    public func localize(_ key: String, _ args: [Any]?) -> String { key }
}
