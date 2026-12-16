# VMx benchmarks

Dependency-free benchmark harnesses for the TypeScript, Python, Rust, C#, and
Swift flavors, the committed baselines they are compared against, and nothing
that ships in a published package. The method, commands, report format, and
review thresholds are in
[docs/content/performance-methodology.md](../docs/content/performance-methodology.md).

| Path          | Harness                                                        |
| ------------- | -------------------------------------------------------------- |
| `typescript/` | `node --expose-gc benchmarks/typescript/run.mjs`               |
| `python/`     | `uv run --project langs/python python benchmarks/python/run.py` |
| `rust/`       | `cargo run --release --locked --manifest-path benchmarks/rust/Cargo.toml --` |
| `csharp/`     | `dotnet run -c Release --project benchmarks/csharp/VMx.Benchmarks.csproj --` |
| `swift/`      | `swift run -c release --package-path benchmarks/swift/VMxBenchmarks VMxBenchmarks` (macOS) |
| `baselines/`  | Reports recorded on a described machine (see `hardware`), compared with `tools/compare-benchmarks.py` |
