import Combine
//
// TokenPagedComposition.swift — accumulated, forward-only token pagination.
//
import Foundation

/// The caller owns the items: the composition never disposes an item (spec 21 §6.2, ADR-0273).
/// The optional `cleanupItem` callback is the caller's release for each item the composition
/// displaces, drops uncommitted, or holds at disposal (ADR-0301).
public final class TokenPagedComposition<TVM, TToken> {
    public typealias Page = ([TVM], TToken?)
    public typealias FetchNext = (TToken?) async throws -> Page
    public typealias PagesEqual = ([TVM], [TVM]) -> Bool
    public typealias CleanupItem = (TVM) -> Void

    private let fetchNext: FetchNext
    private let autoConstructOnAdd: Bool
    private let pagesEqual: PagesEqual
    private let cleanupItem: CleanupItem?
    private let stateQueue = DispatchQueue(label: "VMx.TokenPagedComposition.state")
    private var _items: [TVM] = []
    private var _currentToken: TToken?
    private var loadedOnce = false
    private var operationGeneration = 0
    private var disposed = false
    private let collectionChangedSubject = PassthroughSubject<CollectionChangedEvent, Never>()
    private let propertyChangedSubject = PassthroughSubject<String, Never>()
    private let commandChangedSubject = PassthroughSubject<Void, Never>()
    /// The native nodes `items`, `currentToken` and `hasMore` (R15.1,
    /// ReactiveObjectNodes.swift). A load commits them after its
    /// `stateQueue` commit and before its notifications (R15.2).
    var _reactiveNatives = ReactiveObjectNatives()

    public private(set) var loadMoreCommand: AsyncRelayCommand
    public private(set) var refreshCommand: AsyncRelayCommand

    /// Creates a composition. `cleanupItem` releases each item the composition displaces,
    /// drops uncommitted, or holds at disposal; pass `nil` for no callback (ADR-0301).
    public init(
        fetchNext: @escaping FetchNext,
        autoConstructOnAdd: Bool,
        pagesEqual: @escaping PagesEqual,
        cleanupItem: CleanupItem?
    ) {
        self.fetchNext = fetchNext
        self.autoConstructOnAdd = autoConstructOnAdd
        self.pagesEqual = pagesEqual
        self.cleanupItem = cleanupItem

        // Phase 1: placeholders, so every stored property is set before the
        // self-capturing commands are built. Placeholders have no task and
        // a predicate that is always false (#1922).
        loadMoreCommand = AsyncRelayCommand(
            body: nil, predicate: { false }, triggers: [], throwOnCancel: false
        )
        refreshCommand = AsyncRelayCommand(
            body: nil, predicate: { false }, triggers: [], throwOnCancel: false
        )

        // Phase 2: the real commands, assigned before `init` returns, so no
        // thread can read a command that `init` has not finished (#1922).
        // Library commands: their predicates run untracked (R10.10).
        loadMoreCommand = AsyncRelayCommand.builder()
            .predicate { [weak self] in self?.hasMore == true && self?.isDisposed == false }
            .triggers(commandChangedSubject.eraseToAnyPublisher())
            .task { [weak self] in try await self?.loadMore() }
            .untrackedPredicate()
            .build()
        refreshCommand = AsyncRelayCommand.builder()
            .predicate { [weak self] in self?.isDisposed == false }
            .triggers(commandChangedSubject.eraseToAnyPublisher())
            .task { [weak self] in try await self?.refresh() }
            .untrackedPredicate()
            .build()
    }

    /// Creates a composition without a cleanup callback.
    public convenience init(
        fetchNext: @escaping FetchNext,
        autoConstructOnAdd: Bool = false,
        pagesEqual: @escaping PagesEqual = { _, _ in false }
    ) {
        self.init(
            fetchNext: fetchNext,
            autoConstructOnAdd: autoConstructOnAdd,
            pagesEqual: pagesEqual,
            cleanupItem: nil
        )
    }

    /// A native node: a read inside a frame is tracked (R15.1).
    public var items: [TVM] { _tracked("items", stateQueue.sync { _items }) }

    /// A native node: a read inside a frame is tracked (R15.1).
    public var currentToken: TToken? {
        _tracked("currentToken", stateQueue.sync { _currentToken })
    }

    /// A native node: a read inside a frame is tracked (R15.1).
    public var hasMore: Bool {
        _tracked("hasMore", stateQueue.sync { !loadedOnce || _currentToken != nil })
    }

    private var isDisposed: Bool { stateQueue.sync { disposed } }

    public var collectionChanged: AnyPublisher<CollectionChangedEvent, Never> {
        collectionChangedSubject.eraseToAnyPublisher()
    }

    public var propertyChanged: AnyPublisher<String, Never> {
        propertyChangedSubject.eraseToAnyPublisher()
    }

    /// Replaces `items` with the given items and `currentToken` with `nextToken`. It fetches
    /// nothing. The composition then counts as loaded, so `hasMore` tells whether `nextToken`
    /// is a token. A load or refresh in flight is superseded: its page is not committed. The
    /// items are not auto-constructed. With `cleanupItem`, the composition owns each given item
    /// as it owns a fetched one, so do not pass an item that it still holds. After `dispose()`
    /// nothing changes and the given items are only released (spec 21 §6.2, ADR-0454). Inside
    /// an evaluation frame it traps (R5.7).
    public func restore(_ items: [TVM], nextToken: TToken?) {
        ReactiveLibrary.trapping("restore(_:nextToken:)", .publication) {
            replace(with: items, nextToken: nextToken, loaded: true)
        }
    }

    /// Returns to the never-loaded state: no items, no token, and `hasMore` is true. It fetches
    /// nothing, and it supersedes a load or refresh in flight as `restore` does. After
    /// `dispose()` it does nothing (spec 21 §6.2, ADR-0454). Inside an evaluation frame it traps
    /// (R5.7).
    public func reset() {
        ReactiveLibrary.trapping("reset()", .publication) {
            replace(with: [], nextToken: nil, loaded: false)
        }
    }

    /// The commit of `restore` and `reset`. The operation start and the state change are one
    /// step on the state queue, so no other operation comes between them.
    private func replace(with items: [TVM], nextToken: TToken?, loaded: Bool) {
        // Replaced items and token are released after the state queue returns, as in `refresh`.
        let commit = stateQueue.sync { () -> (committed: Bool, items: [TVM], token: TToken?) in
            guard !disposed else { return (false, [], nil) }
            operationGeneration += 1
            let displaced = (_items, _currentToken)
            _items = items
            _currentToken = nextToken
            loadedOnce = loaded
            return (true, displaced.0, displaced.1)
        }
        withExtendedLifetime(commit) {}
        guard commit.committed else {
            // The composition holds none of the given items, so it releases them (ADR-0454).
            releaseItems(items)
            return
        }
        // An accumulator that was empty and stays empty is not mutated (ADR-0287).
        publish(reset: !commit.items.isEmpty || !items.isEmpty, releasing: commit.items)
    }

    private func loadMore() async throws {
        // A refresh or another load can commit a terminal token after this
        // command was admitted. Such a load is not an operation start: it
        // fetches nothing and supersedes nothing (spec 21 §6.2, ADR-0169).
        let start = stateQueue.sync { () -> (skip: Bool, token: TToken?, generation: Int) in
            guard !disposed, !loadedOnce || _currentToken != nil else {
                return (true, nil, operationGeneration)
            }
            operationGeneration += 1
            return (false, _currentToken, operationGeneration)
        }
        guard !start.skip else { return }

        let page = try await fetchNext(start.token)
        let isCurrent = stateQueue.sync {
            !disposed && start.generation == operationGeneration
        }
        // A page of a stale or post-dispose operation is never committed, so the
        // composition releases its items (ADR-0301).
        guard isCurrent else {
            releaseItems(page.0)
            return
        }
        do {
            try constructIfNeeded(page.0, generation: start.generation)
        } catch {
            // The auto-construct rollback has run, so every item is Destructed.
            releaseItems(page.0)
            throw error
        }
        // Replaced user values are released after the state queue returns: a
        // deinit that reads this composition must not re-enter `stateQueue`.
        let commit = stateQueue.sync { () -> (committed: Bool, released: TToken?) in
            guard !disposed, start.generation == operationGeneration else { return (false, nil) }
            _items.append(contentsOf: page.0)
            let released = _currentToken
            _currentToken = page.1
            loadedOnce = true
            return (true, released)
        }
        withExtendedLifetime(commit.released) {}
        guard commit.committed else {
            releaseItems(page.0)
            return
        }
        // An empty page does not mutate the accumulator: no collection event,
        // only the property notifications (spec 21 §6.2, ADR-0287).
        publish(reset: !page.0.isEmpty)
    }

    private func refresh() async throws {
        let generation = stateQueue.sync { () -> Int? in
            guard !disposed else { return nil }
            operationGeneration += 1
            return operationGeneration
        }
        guard let generation else { return }
        let page = try await fetchNext(nil)
        let snapshot = stateQueue.sync { () -> (head: [TVM], count: Int)? in
            guard !disposed, generation == operationGeneration else { return nil }
            return (Array(_items.prefix(page.0.count)), _items.count)
        }
        guard let snapshot else {
            releaseItems(page.0)
            return
        }
        // items and currentToken must describe one loaded prefix (spec 21 §6.2,
        // ADR-0136). A matching page as long as the accumulator refreshes its
        // continuation; a shorter matching non-terminal page keeps the prior one,
        // because its token addresses items the accumulator already holds.
        let headMatches = pagesEqual(page.0, snapshot.head) && snapshot.head.count == page.0.count
        let sameLength = page.0.count == snapshot.count
        let retain = headMatches && (sameLength || (!page.0.isEmpty && page.1 != nil))
        if !retain {
            do {
                try constructIfNeeded(page.0, generation: generation)
            } catch {
                releaseItems(page.0)
                throw error
            }
        }
        // Replaced items and token are released after the state queue returns:
        // a deinit that reads this composition must not re-enter `stateQueue`.
        let commit = stateQueue.sync { () -> (committed: Bool, items: [TVM], token: TToken?) in
            guard !disposed, generation == operationGeneration else { return (false, [], nil) }
            var releasedItems: [TVM] = []
            var releasedToken: TToken?
            if !retain {
                releasedItems = _items
                _items = page.0
            }
            if !retain || sameLength {
                releasedToken = _currentToken
                _currentToken = page.1
            }
            loadedOnce = true
            return (true, releasedItems, releasedToken)
        }
        withExtendedLifetime(commit) {}
        guard commit.committed else {
            releaseItems(page.0)
            return
        }
        if retain {
            // The fetched page is not committed: its items are released after the
            // notification steps (ADR-0301).
            publish(reset: false, releasing: page.0)
        } else {
            // The displaced items are released after the notification steps, so the
            // collection no longer exposes them when the callback runs (ADR-0301).
            publish(reset: true, releasing: commit.items)
        }
    }

    /// The publication of a committed operation, one library mutation (R15.2): the
    /// native nodes commit before the notifications, and `released` is
    /// released after them.
    private func publish(reset: Bool, releasing released: [TVM] = []) {
        ReactiveLibrary.run(.publication) {
            _commitNative(["items", "currentToken", "hasMore"])
            if reset {
                notifyResetIfLive()
            } else {
                notifyPropertiesIfLive()
            }
            releaseItems(released)
        }
    }

    private func constructIfNeeded(_ items: [TVM], generation: Int) throws {
        guard autoConstructOnAdd else { return }
        var constructed: [(item: ComponentVMBase, originalStatus: ConstructionStatus)] = []
        do {
            for item in items {
                // A hook (pagesEqual or an item's construct) may dispose this
                // composition or start a newer operation; stale work stops before
                // it constructs anything else (spec/21 §6).
                let isCurrent = stateQueue.sync { !disposed && generation == operationGeneration }
                guard isCurrent else { return }
                if let vm = item as? ComponentVMBase, !vm.isConstructed {
                    let originalStatus = vm.status
                    try vm.construct()
                    constructed.append((item: vm, originalStatus: originalStatus))
                }
            }
        } catch let originalError {
            // Destruct what this operation constructed, last first, back to
            // Destructed (spec/21 §6.2, ADR-0261). The first compensation failure
            // is the rollback failure, which keeps the original failure (ADR-0123).
            var compensationError: Error?
            for entry in constructed.reversed() {
                let failure = ContainerSupport.compensateAutoConstruct(
                    entry.item, originalStatus: entry.originalStatus
                )
                if let failure, compensationError == nil {
                    compensationError = failure
                }
            }
            if let compensationError {
                throw ContainerRollbackError(
                    originalError: originalError, compensationError: compensationError
                )
            }
            throw originalError
        }
    }

    /// Releases each item through the optional callback, once each, in order. Called
    /// outside `stateQueue`, so the callback may read this composition (ADR-0301).
    private func releaseItems(_ items: [TVM]) {
        guard let cleanupItem else { return }
        for item in items {
            cleanupItem(item)
        }
    }

    private func notifyResetIfLive() {
        guard !isDisposed else { return }
        collectionChangedSubject.send(.reset())
        notifyPropertiesIfLive()
    }

    private func notifyPropertiesIfLive() {
        for name in ["items", "currentToken", "hasMore"] {
            guard !isDisposed else { return }
            propertyChangedSubject.send(name)
        }
        guard !isDisposed else { return }
        commandChangedSubject.send(())
    }

    /// Inside an evaluation frame it traps (R5.7); the native nodes are
    /// dropped (R15.1).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .call) {
            let disposal = stateQueue.sync { () -> (shouldDispose: Bool, held: [TVM]) in
                guard !disposed else { return (false, []) }
                disposed = true
                return (true, _items)
            }
            guard disposal.shouldDispose else { return }
            loadMoreCommand.dispose()
            refreshCommand.dispose()
            collectionChangedSubject.send(completion: .finished)
            propertyChangedSubject.send(completion: .finished)
            commandChangedSubject.send(completion: .finished)
            // The items the composition holds are released after the dispose steps, once
            // (ADR-0301).
            releaseItems(disposal.held)
            _releaseNativeNodes()
        }
    }
}

extension TokenPagedComposition: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.tokenPaged }
}
