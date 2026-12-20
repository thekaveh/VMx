/**
 * Notification primitives. See spec/16-notifications.md.
 */

export enum NotificationType {
  Error = "Error",
  Notification = "Notification",
  Confirmation = "Confirmation",
}

export enum NotificationReaction {
  Pending = "Pending",
  Approve = "Approve",
  Reject = "Reject",
}

/**
 * An immutable notification: a type and a message. Two notifications with the
 * same type and message are still different instances.
 * See spec/16-notifications.md §1.3.
 */
export class Notification {
  constructor(
    readonly type: NotificationType,
    readonly message: string,
  ) {}
}
