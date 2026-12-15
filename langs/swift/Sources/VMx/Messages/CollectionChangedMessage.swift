//
// CollectionChangedMessage — hub envelope emitted by ServicedObservableCollection,
// KeyedServicedObservableCollection, ObservableDictionary, CompositeVM, and
// GroupVM.
//
// See spec/21-collections.md §2, spec/01-concepts.md §1.4, ADR-0024, and
// ADR-0142.
//
import Foundation

/// Hub message published by `ServicedObservableCollection<T>`,
/// `KeyedServicedObservableCollection<Key, T>`, and `ObservableDictionary`
/// on each mutation.
///
/// `CompositeVM` and `GroupVM` publish `CollectionChangedMessage<ComponentVMBase>`
/// after each local `collectionChanged` event, with the container as sender
/// (ADR-0142).
///
/// Conforms to `Message` so it is routable through `MessageHubProtocol`.
/// Subscribers may downcast `any Message` to `CollectionChangedMessage<T>` or
/// filter by identity (`sender === collection`).
public struct CollectionChangedMessage<T>: Message {
    /// The collection, dictionary or container that sent this message.
    public let senderObject: AnyObject
    /// The sender's name. A collection or dictionary message carries its type
    /// name (e.g. `"ServicedObservableCollection"`). A `CompositeVM` or
    /// `GroupVM` message, including one from a subclass, carries the
    /// container's `name` (ADR-0194).
    public let senderName: String
    /// The kind of mutation.
    public let action: CollectionChangedAction
    /// Items added or replacing an existing item (empty for remove/reset).
    public let newItems: [T]
    /// Items removed or being replaced (empty for add/reset).
    public let oldItems: [T]
    /// Insertion/removal/replacement index, or -1 when not applicable (reset).
    public let index: Int
    /// Position before the mutation, or -1 when there is no old position.
    public let oldIndex: Int
    /// Position after the mutation, or -1 when there is no new position.
    public let newIndex: Int

    /// Creates a collection-change message. The explicit old/new positions are
    /// defaulted so existing callers that provide only the legacy `index`
    /// remain source-compatible.
    public init(
        senderObject: AnyObject,
        senderName: String,
        action: CollectionChangedAction,
        newItems: [T],
        oldItems: [T],
        index: Int,
        oldIndex: Int = -1,
        newIndex: Int = -1
    ) {
        self.senderObject = senderObject
        self.senderName = senderName
        self.action = action
        self.newItems = newItems
        self.oldItems = oldItems
        self.index = index
        self.oldIndex = oldIndex
        self.newIndex = newIndex
    }

    /// Spec alias of `senderObject`. Matches the `sender` field name in
    /// C# / Python / TypeScript flavors.
    public var sender: AnyObject { senderObject }
}

// MARK: — Convenience factories

extension CollectionChangedMessage {
    /// An Add message for a single item appended at `index`.
    public static func forAdd(
        sender: AnyObject,
        senderName: String,
        item: T,
        index: Int
    ) -> CollectionChangedMessage<T> {
        .init(
            senderObject: sender, senderName: senderName,
            action: .add, newItems: [item], oldItems: [], index: index,
            oldIndex: -1, newIndex: index)
    }

    /// A Remove message for a single item that was at `index` before removal.
    public static func forRemove(
        sender: AnyObject,
        senderName: String,
        item: T,
        index: Int
    ) -> CollectionChangedMessage<T> {
        .init(
            senderObject: sender, senderName: senderName,
            action: .remove, newItems: [], oldItems: [item], index: index,
            oldIndex: index, newIndex: -1)
    }

    /// A Replace message for an item replaced in-place at `index`.
    public static func forReplace(
        sender: AnyObject,
        senderName: String,
        newItem: T,
        oldItem: T,
        index: Int
    ) -> CollectionChangedMessage<T> {
        .init(
            senderObject: sender, senderName: senderName,
            action: .replace, newItems: [newItem], oldItems: [oldItem], index: index,
            oldIndex: index, newIndex: index)
    }

    /// A Move message for an existing item relocated without replacement.
    public static func forMove(
        sender: AnyObject,
        senderName: String,
        item: T,
        from oldIndex: Int,
        to newIndex: Int
    ) -> CollectionChangedMessage<T> {
        .init(
            senderObject: sender, senderName: senderName,
            action: .move, newItems: [item], oldItems: [item], index: newIndex,
            oldIndex: oldIndex, newIndex: newIndex)
    }

    /// A Reset message (clear or batch update). `index` is -1.
    public static func forReset(
        sender: AnyObject,
        senderName: String
    ) -> CollectionChangedMessage<T> {
        .init(
            senderObject: sender, senderName: senderName,
            action: .reset, newItems: [], oldItems: [], index: -1,
            oldIndex: -1, newIndex: -1)
    }
}
