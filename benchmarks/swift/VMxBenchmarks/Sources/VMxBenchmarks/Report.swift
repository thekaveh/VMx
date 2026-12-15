import Darwin
import Foundation
import VMx

// ── JSON ─────────────────────────────────────────────────────────────────

/// A JSON value whose objects keep their keys in insertion order, so the
/// report reads in the same field order as the other harnesses' reports.
enum JSON {
    case null
    case bool(Bool)
    case int(Int)
    case double(Double)
    case string(String)
    case array([JSON])
    case object([(String, JSON)])

    /// Two-space indented text, as `JSON.stringify(value, null, 2)` writes it.
    func encoded(indent: String = "") -> String {
        let inner = indent + "  "
        switch self {
        case .null: return "null"
        case let .bool(value): return value ? "true" : "false"
        case let .int(value): return String(value)
        case let .double(value): return value.isFinite ? "\(value)" : "null"
        case let .string(value): return JSON.quoted(value)
        case let .array(values):
            if values.isEmpty { return "[]" }
            let items = values.map { inner + $0.encoded(indent: inner) }
            return "[\n" + items.joined(separator: ",\n") + "\n" + indent + "]"
        case let .object(fields):
            if fields.isEmpty { return "{}" }
            let items = fields.map { key, value in
                inner + JSON.quoted(key) + ": " + value.encoded(indent: inner)
            }
            return "{\n" + items.joined(separator: ",\n") + "\n" + indent + "}"
        }
    }

    private static func quoted(_ text: String) -> String {
        var result = "\""
        for scalar in text.unicodeScalars {
            switch scalar {
            case "\"": result += "\\\""
            case "\\": result += "\\\\"
            case "\n": result += "\\n"
            case "\r": result += "\\r"
            case "\t": result += "\\t"
            case _ where scalar.value < 0x20: result += String(format: "\\u%04x", scalar.value)
            default: result.unicodeScalars.append(scalar)
            }
        }
        return result + "\""
    }
}

// ── Environment ──────────────────────────────────────────────────────────

/// Runs `arguments` through /usr/bin/env and returns its trimmed standard
/// output, or nil when it cannot start or exits non-zero.
private func runProcess(_ arguments: [String], in directory: URL?, mergeStandardError: Bool = false)
    -> String?
{
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    process.arguments = arguments
    if let directory { process.currentDirectoryURL = directory }
    let pipe = Pipe()
    process.standardOutput = pipe
    process.standardError = mergeStandardError ? pipe : FileHandle.nullDevice
    do {
        try process.run()
    } catch {
        return nil
    }
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    guard process.terminationStatus == 0 else { return nil }
    return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
}

/// The harness's own source folder, so git reads this checkout whatever the
/// working directory is; nil when the build moved away from its sources.
private func sourceDirectory() -> URL? {
    let directory = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    var isDirectory: ObjCBool = false
    let exists = FileManager.default.fileExists(atPath: directory.path, isDirectory: &isDirectory)
    return exists && isDirectory.boolValue ? directory : nil
}

/// The first line of `swift --version`, the toolchain on PATH.
private func swiftVersion() -> String {
    let output = runProcess(["swift", "--version"], in: nil, mergeStandardError: true) ?? ""
    let line = output.split(separator: "\n").first {
        !$0.trimmingCharacters(in: .whitespaces).isEmpty
    }
    return line.map { $0.trimmingCharacters(in: .whitespaces) } ?? "unknown"
}

private func sysctlString(_ name: String) -> String? {
    var size = 0
    guard sysctlbyname(name, nil, &size, nil, 0) == 0, size > 0 else { return nil }
    var buffer = [CChar](repeating: 0, count: size)
    guard sysctlbyname(name, &buffer, &size, nil, 0) == 0 else { return nil }
    let text = buffer.withUnsafeBufferPointer { pointer in
        String(cString: pointer.baseAddress!)
    }
    return text.isEmpty ? nil : text
}

private var architecture: String {
    #if arch(arm64)
        return "arm64"
    #elseif arch(x86_64)
        return "x86_64"
    #else
        return "unknown"
    #endif
}

private var profile: String {
    #if DEBUG
        return "debug"
    #else
        return "release"
    #endif
}

// ── Report ───────────────────────────────────────────────────────────────

private func caseReport(_ entry: Case) -> JSON {
    let stats = Stats(entry.samples)
    return .object([
        ("id", .string(entry.id)),
        ("unit", .string("ns/op")),
        ("params", entry.params),
        ("ops", .int(entry.ops)),
        ("median", .double(stats.median)),
        ("mad", .double(stats.mad)),
        ("rel_mad", .double(stats.relMad)),
        ("min", .double(stats.min)),
        ("max", .double(stats.max)),
        ("samples", .array(entry.samples.map { .double($0) })),
    ])
}

func report(options: Options, slowdown: [String: Int], cases: [Case], probe: [(String, JSON)])
    -> JSON
{
    let directory = sourceDirectory()
    let commit = runProcess(["git", "rev-parse", "HEAD"], in: directory)
    let status = runProcess(["git", "status", "--porcelain"], in: directory)
    let timestamp = ISO8601DateFormatter()
    timestamp.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    let info = ProcessInfo.processInfo
    return .object([
        ("schema", .string("vmx-bench/1")),
        ("flavor", .string("swift")),
        ("timestamp", .string(timestamp.string(from: Date()))),
        ("commit", commit.map { .string($0) } ?? .null),
        ("dirty", .bool(!(status ?? "").isEmpty)),
        ("package_version", .string(VMxVersion.current)),
        (
            "runtime",
            .object([
                ("name", .string("swift")),
                ("version", .string(swiftVersion())),
                ("profile", .string(profile)),
            ])
        ),
        (
            "hardware",
            .object([
                ("cpu_model", .string(sysctlString("machdep.cpu.brand_string") ?? "unknown")),
                ("logical_cores", .int(info.activeProcessorCount)),
                ("arch", .string(architecture)),
                ("platform", .string("darwin")),
                ("os_description", .string(info.operatingSystemVersionString)),
            ])
        ),
        (
            "workload",
            .object([
                ("seed", .int(options.seed)),
                ("warmup_rounds", .int(options.warmup)),
                ("measured_rounds", .int(options.rounds)),
                ("order", .string("rotated: round r starts at case r mod n")),
                ("quick", .bool(options.quick)),
                ("gc", .string("arc")),
                ("slowdown", .object(slowdown.keys.sorted().map { ($0, .int(slowdown[$0] ?? 0)) })),
            ])
        ),
        ("cases", .array(cases.map(caseReport))),
        ("probes", .object([("lifecycle.memory", .object(probe))])),
    ])
}
