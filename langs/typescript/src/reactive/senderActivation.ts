/**
 * Trigger (f) of registered reactive state (R4.2), and the recorder of R4.5 (internal): a subscription that names a
 * sender activates the view-model that the hub knows by that name.
 *
 * `ComponentVMBase` installs the activation from its static block, so the hub helpers reach it without importing a
 * view-model class: a bundle that has none, such as `@thekaveh/vmx/testing`, carries no activation code.
 */
import { canonicalSender } from "../messages/canonicalSender.js";

let activateViewModel: ((identity: object) => void) | null = null;

/** Installs the activation of an object that is a view-model; any other object is ignored. */
export function setSenderActivation(activation: (identity: object) => void): void {
  activateViewModel = activation;
}

/**
 * Activates the view-model that the hub knows as `sender`, the innermost one that a forwarding decorator wraps. A
 * sender that is no view-model (a form, a collection, a value that is no object) activates nothing.
 */
export function activateSender(sender: unknown): void {
  if (typeof sender === "object" && sender !== null) activateViewModel?.(canonicalSender(sender));
}
