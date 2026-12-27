/**
 * The VMs whose hub messages belong to `vm`: the object itself and every VM
 * its public `wrappedBase` chain reaches. A forwarding decorator delegates its
 * hub and setters to the wrapped VM, which sends each message as its own
 * sender (ADR-0213). A `wrappedBase` getter that throws ends the chain.
 */
export function messageSenders(vm: object): ReadonlySet<unknown> {
  const senders = new Set<unknown>([vm]);
  let current: unknown = vm;
  for (;;) {
    let next: unknown;
    try {
      next = (current as { readonly wrappedBase?: unknown }).wrappedBase;
    } catch {
      return senders;
    }
    if (typeof next !== "object" || next === null || senders.has(next)) return senders;
    senders.add(next);
    current = next;
  }
}
