//
// Search capability micro-interface — `Searchable` — plus the
// `SearchableState` debounced-predicate helper.
//
// Ports langs/typescript/src/capabilities/search.ts and
// langs/typescript/src/capabilities/searchableState.ts. See
// spec/14-capabilities.md §2.5 and ADR-0014 / ADR-0057.
//
// Swift idiom: bare protocol names (no `I`-prefix), camelCase members.
//
import Combine
import Foundation

/// A VM that exposes a search affordance over its underlying data (CAP-008).
///
/// `searchTerm` is read/write (a concrete VM emits a `PropertyChangedMessage`
/// when it changes, per spec/14 §2.5); `search()` applies the current term.
public protocol Searchable {
    /// The current search term.
    var searchTerm: String { get set }
    /// Whether `search()` may currently be invoked.
    func canSearch() -> Bool
    /// Apply the current `searchTerm`.
    func search()
}

/// Composition-friendly helper implementing `Searchable` over a lazily-read
/// item source and a `(item, term) -> Bool` predicate. Mirrors
/// `searchableState.ts` (ADR-0014).
///
/// `filtered` is recomputed on each debounced term change, explicit `search()`
/// call, and optional source-change pulse. Source completion stops automatic
/// refresh without completing `filtered`.
public final class SearchableState<T>: Searchable {
    private let itemsProvider: () -> [T]
    private let predicate: (T, String) -> Bool
    private let termSubject = CurrentValueSubject<String, Never>("")
    private let filteredSubject: CurrentValueSubject<[T], Never>
    private let forceSearchSubject = PassthroughSubject<Void, Never>()
    private var subscription: AnyCancellable?
    private var disposed = false
    /// The native node `searchTerm` (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    /// - Parameters:
    ///   - items: lazily-read source of items (re-read on each recompute).
    ///   - predicate: returns `true` when an item matches the given term.
    ///   - debounce: delay applied to term-change recomputes (default 1s);
    ///     `search()` recomputes immediately, bypassing the debounce.
    ///   - scheduler: scheduler the debounce runs on (default `.main`).
    ///   - sourceChanges: optional payload-free invalidation publisher. Each
    ///     value immediately re-reads `items` with the current term.
    public init(
        items: @escaping () -> [T],
        predicate: @escaping (T, String) -> Bool,
        debounce: DispatchQueue.SchedulerTimeType.Stride = .seconds(1),
        scheduler: DispatchQueue = .main,
        sourceChanges: AnyPublisher<Void, Never>? = nil
    ) {
        self.itemsProvider = items
        self.predicate = predicate
        self.filteredSubject = CurrentValueSubject(items().filter { predicate($0, "") })

        // Skip the seeded "" so construction starts no term debounce
        // (SRCH-008, ADR-0198).
        let debouncedTerm =
            termSubject
            .dropFirst()
            .debounce(for: debounce, scheduler: scheduler)
            .eraseToAnyPublisher()
        let forcedTerm =
            forceSearchSubject
            .map { [weak self] _ in self?.termSubject.value ?? "" }
            .eraseToAnyPublisher()
        let sourceTerm =
            (sourceChanges
            ?? Empty<Void, Never>(completeImmediately: false).eraseToAnyPublisher())
            .map { [weak self] _ in self?.termSubject.value ?? "" }
            .eraseToAnyPublisher()

        self.subscription = Publishers.Merge3(debouncedTerm, forcedTerm, sourceTerm)
            .sink { [weak self] term in
                guard let self, !self.disposed else { return }
                self.filteredSubject.send(self.applyFilter(term))
            }

        // Close the initial snapshot/attach gap. Callers cannot observe the
        // constructor-only first value; later pulses flow through the merged
        // subscription above.
        if sourceChanges != nil {
            filteredSubject.send(applyFilter(termSubject.value))
        }
    }

    /// The current search term. Reads empty once disposed — parity with
    /// C#/Python/TypeScript, whose getters return "" after dispose rather than the
    /// frozen last value (Combine's `CurrentValueSubject.value` retains it).
    ///
    /// A native node: a read inside a frame is tracked (R15.1). A term change
    /// is one library mutation that commits it before the term is sent
    /// (R15.2); inside an evaluation frame an assignment traps (R5.7).
    public var searchTerm: String {
        get {
            _tracked("searchTerm", disposed ? "" : termSubject.value)
        }
        set {
            ReactiveLibrary.trapping("searchTerm assignment", .publication) {
                // Inert once disposed (parity with the other flavors' guarded setters).
                guard !disposed else { return }
                // Spec wording is "emission on a new value" — guard against no-op
                // re-sets so the debounce + recompute don't fire when unchanged.
                guard newValue != termSubject.value else { return }
                _commitNative(["searchTerm"])
                termSubject.send(newValue)
            }
        }
    }

    /// The current filtered view, recomputed on each debounced term change,
    /// explicit `search()`, and optional source-change pulse. Completes only on
    /// `dispose()`.
    public var filtered: AnyPublisher<[T], Never> {
        filteredSubject.eraseToAnyPublisher()
    }

    /// `true` while the source is non-empty.
    public func canSearch() -> Bool {
        !itemsProvider().isEmpty
    }

    /// Force an immediate recompute against the current term (bypasses debounce).
    /// A library operation (R5.7): it runs untracked, and inside an
    /// evaluation frame it traps.
    public func search() {
        ReactiveLibrary.trapping("search()", .publication) {
            guard !disposed else { return }
            forceSearchSubject.send(())
        }
    }

    private func applyFilter(_ term: String) -> [T] {
        itemsProvider().filter { predicate($0, term) }
    }

    /// Complete `filtered` and halt further notifications. Idempotent. The
    /// term reads empty from here, so `searchTerm` commits when it was not
    /// empty; the native node is then dropped (R15.1).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .mutation) {
            guard !disposed else { return }
            disposed = true
            if !termSubject.value.isEmpty { _commitNative(["searchTerm"]) }
            subscription?.cancel()
            subscription = nil
            termSubject.send(completion: .finished)
            filteredSubject.send(completion: .finished)
            forceSearchSubject.send(completion: .finished)
            _releaseNativeNodes()
        }
    }
}

extension SearchableState: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.search }
}
