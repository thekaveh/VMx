using System.Linq.Expressions;
using System.Reactive.Linq;
using VMx.Internal;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Messages;

/// <summary>
/// Convenience extension over <see cref="VMx.Services.IMessageHub"/> that returns an
/// <c>IObservable&lt;TProperty&gt;</c> of property values rather than the full
/// <see cref="PropertyChangedMessage{TSender}"/> envelope.
///
/// The helper filters the hub's message stream to matching
/// <see cref="PropertyChangedMessage{TSender}"/> instances and reads the property value
/// from the sender via the compiled getter (snapshot at delivery time).
///
/// This helper is informative-only (ADR-0032); the underlying <c>Messages</c> stream is
/// the conformance-tested contract.
/// </summary>
public static class PropertyValueChangedExtensions
{
    /// <summary>
    /// Returns an observable that emits the current value of
    /// <paramref name="propertyExpression"/> on <paramref name="source"/> every time a
    /// matching <see cref="PropertyChangedMessage{TSender}"/> arrives on the hub.
    /// </summary>
    /// <typeparam name="TSource">Type of the sender.</typeparam>
    /// <typeparam name="TProperty">Type of the property being observed.</typeparam>
    /// <param name="hub">The message hub to filter.</param>
    /// <param name="source">
    ///   The specific sender instance to watch.  Reference equality is used.
    /// </param>
    /// <param name="propertyExpression">
    ///   A simple member-access expression identifying the property, e.g.
    ///   <c>vm => vm.IsValid</c>.  The expression is compiled once per call;
    ///   all subscriptions to the returned observable share that compilation.
    /// </param>
    /// <returns>Cold observable; each subscription observes the sender's route on <paramref name="hub"/>
    /// (see <see cref="VMx.Services.MessageHubExtensions.MessagesFrom"/>).
    /// A subscriber that throws stays attached, and its failure is discarded
    /// (spec/03 §3.4 and §3.6, ADR-0191).</returns>
    public static IObservable<TProperty> PropertyValueChangedMessagesFor<TSource, TProperty>(
        this VMx.Services.IMessageHub hub,
        TSource source,
        Expression<Func<TSource, TProperty>> propertyExpression)
        where TSource : notnull
    {
        var propertyName = ExtractPropertyName(propertyExpression);
        var getter = propertyExpression.Compile();

        // The sender route matches the canonical sender identity (spec/03 §7.1 step 1,
        // ADR-0233), not the message's generic sender type: real VMs publish
        // PropertyChangedMessage<IComponentVM>, which is not an
        // IPropertyChangedMessage<TSource> for a concrete TSource.
        return new ActivatingObservable<TProperty>(source, new IsolatedObservable<TProperty>(hub.MessagesFrom(source)
            .Where(m => m is IPropertyChangedMessage<object> propertyChanged
                && propertyChanged.PropertyName == propertyName)
            .Select(_ => getter(source))));
    }

    internal static string ExtractPropertyName<TSource, TProperty>(
        Expression<Func<TSource, TProperty>> expression)
    {
        if (expression.Body is MemberExpression memberExpr)
            return memberExpr.Member.Name;

        throw new ArgumentException(
            $"Expression '{expression}' does not refer to a simple property member.",
            nameof(expression));
    }
}
