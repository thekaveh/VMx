namespace VMx.Capabilities;

/// <summary>
/// One option of a <see cref="ChoiceState{T}"/>: a value and how to show it
/// (spec/14-capabilities.md §5.3, ADR-0449). Two rows with equal members are equal.
/// </summary>
/// <typeparam name="T">The type of the values.</typeparam>
/// <param name="Value">The value, as it stands in <see cref="ChoiceState{T}.Values"/>.</param>
/// <param name="Label">The text of the option.</param>
/// <param name="IsCurrent">True for the row of <see cref="ChoiceState{T}.Current"/>.</param>
/// <param name="IsEnabled"><see cref="ChoiceState{T}.CanSelect"/> of the value.</param>
/// <param name="IsBeforeCurrent">True for the row directly before the current one.</param>
/// <param name="IsAfterCurrent">True for the row directly after the current one.</param>
public sealed record ChoiceOption<T>(
    T Value,
    string Label,
    bool IsCurrent,
    bool IsEnabled,
    bool IsBeforeCurrent,
    bool IsAfterCurrent);
