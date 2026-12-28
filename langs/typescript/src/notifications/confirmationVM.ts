/**
 * ConfirmationVM — render-side ViewModel for a confirmation Notification.
 *
 * See spec/16-notifications.md §ConfirmationVM and ADR-0031.
 */
import type { SchedulerLike } from "rxjs";
import { RelayCommand } from "../commands/relayCommand.js";
import { markLibraryCommand } from "../reactive/commandSwitch.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";
import type { Notification } from "./notification.js";
import { NotificationReaction } from "./notification.js";
import type { INotificationHub } from "./notificationHub.js";
import { NotificationVM } from "./notificationVM.js";

/** Default lifespan for ConfirmationVM: 300 seconds (in milliseconds). */
const DEFAULT_LIFESPAN_MS = 300_000;

/**
 * Render-side ViewModel for a confirmation {@link Notification}.
 *
 * Extends {@link NotificationVM} with explicit {@link approveCommand} and
 * {@link rejectCommand}. Default lifespan is 300 000 ms (300 seconds).
 *
 * Unlike {@link NotificationVM}, ConfirmationVM does **not** auto-resolve on
 * lifespan expiry — timeout means "user did not decide".
 */
export class ConfirmationVM extends NotificationVM {
  readonly approveCommand: RelayCommand;
  readonly rejectCommand: RelayCommand;

  /** Set first in dispose(), so both commands report canExecute false (ADR-0196). */
  #disposing = false;

  constructor(
    notification: Notification,
    hub: INotificationHub,
    scheduler: SchedulerLike,
    lifespanMs?: number,
    tickIntervalMs?: number,
  ) {
    super(
      notification,
      hub,
      scheduler,
      lifespanMs ?? DEFAULT_LIFESPAN_MS,
      tickIntervalMs,
    );

    this.approveCommand = markLibraryCommand(
      RelayCommand.builder()
        .task(() => this.resolveWith(NotificationReaction.Approve))
        .predicate(() => !this.#disposing)
        .build(),
    );

    this.rejectCommand = markLibraryCommand(
      RelayCommand.builder()
        .task(() => this.resolveWith(NotificationReaction.Reject))
        .predicate(() => !this.#disposing)
        .build(),
    );
  }

  /**
   * ConfirmationVM never auto-resolves, so it declines to arm the
   * lifespan expiry timer at all — there is no work for it to do on fire
   * (spec/16-notifications.md §7).
   * (Observable behavior is unchanged: timeout still means "user did not
   * decide" and the notification remains pending.)
   */
  protected override armsExpiryTimer(): boolean {
    return false;
  }

  /**
   * ConfirmationVM does NOT auto-resolve on lifespan expiry.
   * Timeout means "user did not decide"; the notification remains pending.
   * Retained as a defensive no-op in case a subclass re-arms the timer.
   */
  protected override onExpire(): void {
    // Intentional no-op. ConfirmationVM requires an explicit user action.
  }

  /**
   * Delegates to base dispose, then disposes the commands. The base marks the
   * VM disposed first, so an observer that runs while a command is disposed
   * cannot resolve the hub (#753). Every command reports `canExecute()` false
   * from the start of this call (spec/16 §6.2, ADR-0196).
   */
  override dispose(): void {
    // R5.7: refused inside an evaluation frame, before anything changes.
    nativeTracking?.refuse("dispose()");
    this.#disposing = true;
    super.dispose();
    this.approveCommand.dispose();
    this.rejectCommand.dispose();
  }
}
