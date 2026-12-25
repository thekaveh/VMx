//
// PagedComposition.swift — paged view over a source array.
//
// Implements Pageable (CAP-022, ADR-0023). See spec/21-collections.md §5.
// Conforms to: COL-016, COL-017, COL-018, COL-019, COL-020, COL-021, COL-085, COL-086.
//
// Clamping rules (mirror Pageable.swift / CAP-022):
//   - `pageSize` clamps to ≥ 0; `pageSize == 0` disables paging.
//   - `isPagingEnabled` is `pageSize > 0`.
//   - `pageCount` is `ceil(sourceCount / pageSize)` when paging is enabled
//     (0 for an empty source), else 1.
//   - `currentPageIndex` clamps to `[0, max(0, pageCount - 1)]`.
//     Re-clamps when `setSource(_:)` shrinks the source (COL-016).
//   - Navigation verbs are no-ops at the respective bounds (COL-018).
//   - Empty source + paging enabled: `pageCount == 0`, `currentPageIndex == 0`,
//     `items == []`, all navigation verbs are no-ops (COL-020).
//   - `pageSize == 0`: `isPagingEnabled == false`, `pageCount == 1`,
//     `items` yields all source items (COL-019).
//
// For filter-then-page (COL-021): subscribe to `SearchableState<TVM>.filtered`,
// capture the snapshot, and call `setSource(_:)` after each recompute. A
// `FilteredCompositeVM` is an observed source through `init(sourceFiltered:pageSize:)`
// (COL-085, ADR-0305).
//
// Registered reactive state (phase 3b, behind the internal switch): every
// getter of the page state is a native node (R15.1). Each mutation is one
// library mutation that commits the nodes it announces, and `count` with
// `items`, before its first `propertyChanged` send (R15.2); inside an
// evaluation frame it traps (R5.7). The page commands are library commands,
// whose predicates run untracked (R10.10).
//

import Combine

/// A paged view over a source array.
///
/// Decorates an array source with paging semantics, implementing `Pageable`
/// (CAP-022). The source is never mutated; replace it via `setSource(_:)`.
///
/// Thread safety: all access must be on the same thread.
public final class PagedComposition<TVM>: Pageable {

    // MARK: - Private state

    private var _source: [TVM]
    private var _pageSize: Int
    private var _currentPageIndex: Int = 0
    private let _propertyChangedSubject = PassthroughSubject<String, Never>()
    private var _sourceCancellables: Set<AnyCancellable> = []
    private var _disposed = false
    private var builtMoveToFirstPageCommand: RelayCommand?
    private var builtMoveToPreviousPageCommand: RelayCommand?
    private var builtMoveToNextPageCommand: RelayCommand?
    private var builtMoveToLastPageCommand: RelayCommand?
    /// The native nodes (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    // MARK: - Init

    /// Creates a new paged composition.
    /// - Parameters:
    ///   - source: The initial source array of items. Never mutated internally.
    ///   - pageSize: Items per page. `0` (default) disables paging; negative
    ///               values are clamped to `0`.
    public init(source: [TVM] = [], pageSize: Int = 0) {
        self._source = source
        self._pageSize = max(0, pageSize)
    }

    // MARK: - Pageable

    /// Items per page. Setting to `0` disables paging. Negative assignments
    /// clamp to `0`. Re-clamps `currentPageIndex` when the page count changes.
    public var pageSize: Int {
        get { _tracked("pageSize", _pageSize) }
        set {
            ReactiveLibrary.trapping("pageSize assignment", .publication) {
                // After dispose(), paging calls change no state and emit nothing (ADR-0214).
                guard !_disposed else { return }
                let clamped = max(0, newValue)
                guard _pageSize != clamped else { return }
                _pageSize = clamped
                _currentPageIndex = clampIndex(_currentPageIndex)
                _commitNative([
                    "pageSize", "isPagingEnabled", "pageCount", "currentPageIndex", "items",
                    "count",
                ])
                _propertyChangedSubject.send("pageSize")
                _propertyChangedSubject.send("isPagingEnabled")
                _propertyChangedSubject.send("pageCount")
                _propertyChangedSubject.send("currentPageIndex")
                _propertyChangedSubject.send("items")
            }
        }
    }

    /// Zero-based index of the currently visible page. Assignments outside
    /// `[0, pageCount - 1]` are clamped to the nearest bound.
    public var currentPageIndex: Int {
        get { _tracked("currentPageIndex", _currentPageIndex) }
        set {
            ReactiveLibrary.trapping("currentPageIndex assignment", .publication) {
                guard !_disposed else { return }
                movePage(to: clampIndex(newValue))
            }
        }
    }

    /// `ceil(sourceCount / pageSize)` when paging is enabled (0 when source
    /// is empty); `1` when paging is disabled (`pageSize == 0`).
    public var pageCount: Int { _tracked("pageCount", _pageCount) }

    /// `pageCount`, untracked.
    private var _pageCount: Int {
        if _pageSize == 0 { return 1 }
        let n = _source.count
        if n == 0 { return 0 }
        // Equal to ceil(n / pageSize) for n >= 1 without the `n + pageSize - 1`
        // intermediate, which overflows for large page sizes such as Int.max.
        return 1 + (n - 1) / _pageSize
    }

    /// `true` when `pageSize > 0`.
    public var isPagingEnabled: Bool { _tracked("isPagingEnabled", _pageSize > 0) }

    /// Sets `currentPageIndex` to `0`. No-op when already at the first page.
    public func moveToFirstPage() {
        ReactiveLibrary.trapping("moveToFirstPage()", .publication) {
            guard !_disposed else { return }
            movePage(to: 0)
        }
    }

    /// Decrements `currentPageIndex`. No-op when already at `0`.
    public func moveToPreviousPage() {
        ReactiveLibrary.trapping("moveToPreviousPage()", .publication) {
            guard !_disposed else { return }
            guard _currentPageIndex > 0 else { return }
            movePage(to: _currentPageIndex - 1)
        }
    }

    /// Increments `currentPageIndex`. No-op when already at `pageCount - 1`
    /// or when `pageCount == 0` (empty source).
    public func moveToNextPage() {
        ReactiveLibrary.trapping("moveToNextPage()", .publication) {
            guard !_disposed else { return }
            guard _currentPageIndex < _pageCount - 1 else { return }
            movePage(to: _currentPageIndex + 1)
        }
    }

    /// Sets `currentPageIndex` to `pageCount - 1`. No-op when already last
    /// or when `pageCount == 0` (empty source).
    public func moveToLastPage() {
        ReactiveLibrary.trapping("moveToLastPage()", .publication) {
            guard !_disposed else { return }
            let last = _pageCount - 1
            guard _currentPageIndex < last else { return }
            movePage(to: last)
        }
    }

    // MARK: - Page commands (COL-086)

    /// Runs `moveToFirstPage()`. Enabled when `currentPageIndex > 0`. This pager
    /// owns the command: `dispose()` disposes it, and callers must not.
    public var moveToFirstPageCommand: RelayCommand {
        if let command = builtMoveToFirstPageCommand { return command }
        let command = buildPageCommand(
            predicate: { [weak self] in (self?.currentPageIndex ?? 0) > 0 },
            task: { [weak self] in self?.moveToFirstPage() }
        )
        builtMoveToFirstPageCommand = command
        return command
    }

    /// Runs `moveToPreviousPage()`. Enabled when `currentPageIndex > 0`. This
    /// pager owns the command: `dispose()` disposes it, and callers must not.
    public var moveToPreviousPageCommand: RelayCommand {
        if let command = builtMoveToPreviousPageCommand { return command }
        let command = buildPageCommand(
            predicate: { [weak self] in (self?.currentPageIndex ?? 0) > 0 },
            task: { [weak self] in self?.moveToPreviousPage() }
        )
        builtMoveToPreviousPageCommand = command
        return command
    }

    /// Runs `moveToNextPage()`. Enabled when `currentPageIndex < pageCount - 1`.
    /// This pager owns the command: `dispose()` disposes it, and callers must not.
    public var moveToNextPageCommand: RelayCommand {
        if let command = builtMoveToNextPageCommand { return command }
        let command = buildPageCommand(
            predicate: { [weak self] in
                self.map { $0.currentPageIndex < $0.pageCount - 1 } ?? false
            },
            task: { [weak self] in self?.moveToNextPage() }
        )
        builtMoveToNextPageCommand = command
        return command
    }

    /// Runs `moveToLastPage()`. Enabled when `currentPageIndex < pageCount - 1`.
    /// This pager owns the command: `dispose()` disposes it, and callers must not.
    public var moveToLastPageCommand: RelayCommand {
        if let command = builtMoveToLastPageCommand { return command }
        let command = buildPageCommand(
            predicate: { [weak self] in
                self.map { $0.currentPageIndex < $0.pageCount - 1 } ?? false
            },
            task: { [weak self] in self?.moveToLastPage() }
        )
        builtMoveToLastPageCommand = command
        return command
    }

    // MARK: - PagedComposition-specific surface

    /// Items on the current page.
    ///
    /// Returns all source items when paging is disabled (`pageSize == 0`).
    /// Returns an empty array when the source is empty.
    public var items: [TVM] { _tracked("items", pageItems) }

    /// `items`, untracked.
    private var pageItems: [TVM] {
        if _pageSize == 0 { return _source }
        if _source.isEmpty { return [] }
        // currentPageIndex is clamped to [0, pageCount - 1], so start <= count - 1
        // and the product cannot overflow. Adding the remaining length instead
        // of pageSize keeps `end` in range for any page size.
        let start = _currentPageIndex * _pageSize
        let end = start + min(_pageSize, _source.count - start)
        return Array(_source[start..<end])
    }

    /// Number of items on the current page (not the total source count).
    public var count: Int { _tracked("count", pageItems.count) }

    /// Publisher that emits a property name whenever that property changes.
    public var propertyChanged: AnyPublisher<String, Never> {
        _propertyChangedSubject.eraseToAnyPublisher()
    }

    /// Replaces the source array, re-clamps `currentPageIndex`, and
    /// emits `propertyChanged` for the properties that changed.
    ///
    /// Call this after filtering (e.g. from `SearchableState.filtered`) to
    /// compose filter-then-page semantics (COL-021). After `dispose()` the
    /// call changes nothing (ADR-0214).
    public func setSource(_ newSource: [TVM]) {
        ReactiveLibrary.trapping("setSource(_:)", .publication) {
            guard !_disposed else { return }
            _source = newSource
            let clamped = clampIndex(_currentPageIndex)
            let indexChanged = clamped != _currentPageIndex
            if indexChanged { _currentPageIndex = clamped }
            _commitNative(
                indexChanged
                    ? ["pageCount", "currentPageIndex", "items", "count"]
                    : ["pageCount", "items", "count"])
            _propertyChangedSubject.send("pageCount")
            if indexChanged { _propertyChangedSubject.send("currentPageIndex") }
            _propertyChangedSubject.send("items")
        }
    }

    /// Detaches source observation, disposes the page commands that were read,
    /// and completes `propertyChanged`. Idempotent. After disposal, `pageSize`
    /// and `currentPageIndex` writes, the four move calls and `setSource(_:)`
    /// change no state and emit nothing. Reads keep the last page (ADR-0214).
    /// Inside an evaluation frame it traps (R5.7); the native nodes are
    /// dropped (R15.1).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .call) {
            guard !_disposed else { return }
            _disposed = true
            _sourceCancellables.removeAll()
            builtMoveToFirstPageCommand?.dispose()
            builtMoveToPreviousPageCommand?.dispose()
            builtMoveToNextPageCommand?.dispose()
            builtMoveToLastPageCommand?.dispose()
            _propertyChangedSubject.send(completion: .finished)
            _releaseNativeNodes()
        }
    }

    // MARK: - Private helpers

    /// Moves to the clamped page `index`, unless it is current. The native
    /// nodes commit before the first send (R15.2).
    private func movePage(to index: Int) {
        guard _currentPageIndex != index else { return }
        _currentPageIndex = index
        _commitNative(["currentPageIndex", "items", "count"])
        _propertyChangedSubject.send("currentPageIndex")
        _propertyChangedSubject.send("items")
    }

    /// Re-evaluates the page commands when the page index or the page count
    /// changes. Other notifications, such as `items` alone, do not raise.
    private var pageStateChanged: AnyPublisher<Void, Never> {
        propertyChanged
            .filter { $0 == "currentPageIndex" || $0 == "pageCount" }
            .map { _ in () }
            .eraseToAnyPublisher()
    }

    /// Builds one page command. A pager already disposed gets no triggers and
    /// returns a disposed, inert command (ADR-0068, ADR-0214).
    private func buildPageCommand(
        predicate: @escaping () -> Bool,
        task: @escaping () -> Void
    ) -> RelayCommand {
        var builder = RelayCommand.builder().predicate(predicate).task(task).untrackedPredicate()
        if !_disposed {
            builder = builder.triggers(pageStateChanged)
        }
        let command = builder.build()
        // The getter may run inside a computed, where `dispose()` traps (R5.7).
        if _disposed { command.disposeNow() }
        return command
    }

    /// Clamps `index` to `[0, max(0, pageCount - 1)]`.
    /// When `pageCount == 0` (empty source + paging enabled), index stays at 0.
    private func clampIndex(_ index: Int) -> Int {
        let maxIndex = max(0, _pageCount - 1)
        if index < 0 { return 0 }
        if index > maxIndex { return maxIndex }
        return index
    }
}

extension PagedComposition: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.paged }
}

extension PagedComposition where TVM: ComponentVMBase {
    /// Creates a paged view over a CompositeVM source and refreshes the source
    /// snapshot whenever the composite emits `collectionChanged`.
    public convenience init(sourceComposite: CompositeVM<TVM>, pageSize: Int = 0) {
        // Each read is one `snapshot()`, so a removal on another thread cannot
        // trap it (ADR-0187).
        self.init(
            source: sourceComposite.snapshot(),
            pageSize: pageSize
        )
        sourceComposite.collectionChanged
            .sink { [weak self, weak sourceComposite] _ in
                guard let self, !self._disposed, let sourceComposite else { return }
                self.setSource(sourceComposite.snapshot())
            }
            .store(in: &_sourceCancellables)
    }

    /// Creates a paged view over a `FilteredCompositeVM` and replaces the source
    /// with `visible` after each `collectionChanged` reset (spec/21 §5.5,
    /// ADR-0305). The pager pages `visible` in view order and never reads or
    /// changes the view's `current`. After the view is disposed, the pager keeps
    /// its last `visible`.
    public convenience init(sourceFiltered: FilteredCompositeVM<TVM>, pageSize: Int = 0) {
        self.init(
            source: sourceFiltered.visible,
            pageSize: pageSize
        )
        sourceFiltered.collectionChanged
            .sink { [weak self, weak sourceFiltered] _ in
                guard let self, !self._disposed, let sourceFiltered else { return }
                self.setSource(sourceFiltered.visible)
            }
            .store(in: &_sourceCancellables)
    }
}
