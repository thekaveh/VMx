/**
 * NotificationVM — render-side ViewModel for a Notification.
 *
 * See spec/16-notifications.md §NotificationVM and ADR-0031.
 */
import {
  filter,
  type Observable,
  skip,
  skipWhile,
  Subject,
  Subscription,
  take,
  type SchedulerLike,
} from "rxjs";
import { RelayCommand } from "../commands/relayCommand.js";
import { markLibraryCommand } from "../reactive/commandSwitch.js";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";
import { reportUnhandled } from "../services/reportUnhandled.js";
import type { Notification } from "./notification.js";
import { NotificationReaction } from "./notification.js";
import type { INotificationHub } from "./notificationHub.js";

/** Default lifespan for NotificationVM: 60 seconds (in milliseconds). */
const DEFAULT_LIFESPAN_MS = 60_000;

/** The native nodes (R15.1) that a resolution and a decay tick commit. `opacity` reads `remainingMs`. */
const RESOLUTION: readonly string[] = ["isResolved", "remainingMs"];
const DECAY: readonly string[] = ["remainingMs"];

/**
 * Render-side ViewModel for a {@link Notification}.
 *
 * Exposes UI-bindable state:
 * - `notification` — the consumed datum
 * - `lifespanMs` — configured lifespan in milliseconds (default 60 000)
 * - `remainingMs` — decays toward 0 via the injected scheduler, then keeps its
 *   value from the first resolution or disposal (ADR-0197)
 * - `opacity` — derived `remainingMs / lifespanMs`, range [0.0, 1.0]
 * - `isResolved` — `true` once resolved
 * - `dismissCommand` — resolves with Approve and cancels the timer
 * - `propertyChanged` — INPC-style change-notification stream (spec/16-notifications.md §6)
 *
 * Auto-dismiss: when `remainingMs` reaches 0, the VM resolves the notification
 * with {@link NotificationReaction.Approve}.
 * Use {@link ConfirmationVM} for explicit user action instead, or
 * {@link NotificationVM.withoutExpiry} for a notification that stays until it is resolved.
 *
 * Change-notification (spec/16-notifications.md §6): `propertyChanged` emits property names so a
 * binding view can repaint. `isResolved` always emits on resolution; when a
 * `tickIntervalMs` is supplied, `remainingMs`/`opacity` emit periodically while
 * the notification fades. Without a tick interval the two time-varying
 * properties stay poll-only (no recurring scheduler work), preserving the prior
 * behaviour.
 */
export class NotificationVM {
  readonly #notification: Notification;
  readonly #hub: INotificationHub;
  readonly #scheduler: SchedulerLike;
  readonly #lifespanMs: number;
  readonly #tickIntervalMs: number;
  readonly #emitsDecayTicks: boolean;
  readonly #startTime: number;
  readonly #propertyChangedSubject = new Subject<string>();

  #isResolved = false;
  #disposed = false;
  /** Set when the lifespan timer fires; the remaining time is then 0. */
  #expired = false;
  /** Remaining time kept at the first resolution or disposal (ADR-0197). */
  #keptRemainingMs: number | null = null;
  #timerHandle: ReturnType<SchedulerLike["schedule"]> | null = null;
  #pendingSub: Subscription | null = null;
  #tickHandle: Subscription | null = null;

  readonly dismissCommand: RelayCommand;

  constructor(
    notification: Notification,
    hub: INotificationHub,
    scheduler: SchedulerLike,
    lifespanMs?: number,
    tickIntervalMs?: number,
  ) {
    this.#notification = notification;
    this.#hub = hub;
    this.#scheduler = scheduler;
    this.#lifespanMs = lifespanMs ?? DEFAULT_LIFESPAN_MS;
    this.#tickIntervalMs = tickIntervalMs ?? 0;
    this.#emitsDecayTicks = this.#tickIntervalMs > 0 && this.#lifespanMs > 0;
    this.#startTime = scheduler.now();

    // From the start of dispose() the command reports canExecute false, also
    // inside disposal notifications (spec/16 §6.2, ADR-0196).
    this.dismissCommand = markLibraryCommand(
      RelayCommand.builder()
        .task(() => operate(null, this, Self.#dismiss))
        .predicate(() => !this.#disposed)
        .build(),
    );

    // Schedule auto-dismiss at lifespan expiry — unless a subclass opts out
    // (VMX-092). ConfirmationVM never auto-resolves, so arming a full-lifespan
    // (default 300 s) timer only to no-op on fire pins a scheduler action +
    // closure for no effect; it declines via `armsExpiryTimer()`.
    if (this.armsExpiryTimer()) {
      this.#timerHandle = scheduler.schedule(
        () => this.#onExpire(),
        this.#lifespanMs,
      );
    }

    // Subscribe to hub Pending: detect external resolution.
    // skipWhile: skip while notification is NOT yet seen.
    // skip(1): drop the first "present" emission.
    // filter/take(1): fire on the first "gone" emission.
    this.#pendingSub = hub.pending
      .pipe(
        skipWhile((list) => !list.includes(notification)),
        skip(1),
        filter((list) => !list.includes(notification)),
        take(1),
      )
      .subscribe(() => operate(null, this, Self.#notifyExternalResolve));

    // VMX-135: when a tick cadence is requested, periodically raise
    // propertyChanged for the decaying state so a bound view repaints the fade.
    // The recurring action self-terminates once the notification resolves, is
    // disposed, or the decay completes (remainingMs hits 0).
    if (this.#emitsDecayTicks) this.#scheduleDecayTick();
  }

  /**
   * Builds a VM that never auto-dismisses and keeps full opacity (NOTIF-026).
   *
   * The VM arms no lifespan timer and no decay tick. Its `lifespanMs` is the
   * 60 000 ms default, `remainingMs` equals it and `opacity` is 1.0 at every read,
   * also after resolution or disposal. The notification stays pending until
   * `dismissCommand` or the hub resolves it.
   *
   * @param notification - The notification to render.
   * @param hub - Hub used to resolve the notification.
   * @param scheduler - Scheduler for time advancement; a virtual-time scheduler lets a
   *   test advance the clock past the default lifespan.
   */
  static withoutExpiry(
    notification: Notification,
    hub: INotificationHub,
    scheduler: SchedulerLike,
  ): NotificationVM {
    return new NoExpiryNotificationVM(notification, hub, scheduler);
  }

  // ── Public properties ───────────────────────────────────────────────────────

  /** The notification datum consumed by this VM. */
  get notification(): Notification {
    return this.#notification;
  }

  /**
   * INPC-style change-notification stream (spec/16-notifications.md §6): emits the name of each
   * property whose value changed (`isResolved`, and — when a tick interval is
   * configured — `remainingMs`/`opacity` as the notification fades).
   */
  get propertyChanged(): Observable<string> {
    return this.#propertyChangedSubject.asObservable();
  }

  /** Configured lifespan in milliseconds (default 60 000 ms). */
  get lifespanMs(): number {
    return this.#lifespanMs;
  }

  /**
   * Remaining time in milliseconds. Decays toward 0 until the first
   * resolution or disposal, then keeps that value (ADR-0197).
   */
  get remainingMs(): number {
    nativeTracking?.track(this, "remainingMs");
    return this.#keptRemainingMs ?? this.#computeRemainingMs();
  }

  /**
   * Opacity derived as `remainingMs / lifespanMs`, clamped to [0.0, 1.0].
   * Linear decay from 1.0 to 0.0 over `lifespanMs`.
   */
  get opacity(): number {
    if (this.#lifespanMs <= 0) return 0.0;
    return Math.min(1, Math.max(0, this.remainingMs / this.#lifespanMs));
  }

  /** `true` once the notification has been resolved (manually or by timer). */
  get isResolved(): boolean {
    nativeTracking?.track(this, "isResolved");
    return this.#isResolved;
  }

  // ── Public methods ──────────────────────────────────────────────────────────

  /** Disposes resources: cancels the timer, pending subscription, and command. */
  dispose(): void {
    operate("dispose()", this, Self.#dispose);
  }

  static #dispose(this: void, vm: NotificationVM): void {
    if (vm.#disposed) return;
    vm.#disposed = true;
    vm.#keepRemainingMs();
    nativeTracking?.release(vm);
    vm.#cancelTimers();
    vm.#pendingSub?.unsubscribe();
    vm.#pendingSub = null;
    vm.dismissCommand.dispose();
    vm.#propertyChangedSubject.complete();
  }

  // ── Internal ────────────────────────────────────────────────────────────────

  /**
   * Schedules the next periodic decay tick (spec/16-notifications.md §6). Each fired tick raises
   * propertyChanged for the time-varying state and reschedules until the
   * notification resolves, is disposed, or the decay completes.
   */
  #scheduleDecayTick(): void {
    this.#tickHandle = this.#scheduler.schedule(() => {
      if (this.#disposed || this.#isResolved) return;
      operate(null, this, Self.#publishDecay);
      if (this.remainingMs > 0) this.#scheduleDecayTick();
    }, this.#tickIntervalMs);
  }

  /** Emits `propertyName` on the change-notification stream (spec/16-notifications.md §6). */
  #raisePropertyChanged(propertyName: string): void {
    if (!this.#disposed) this.#propertyChangedSubject.next(propertyName);
  }

  /** Raises propertyChanged for the resolved + decay state (spec/16-notifications.md §6). */
  #raiseResolvedChanges(): void {
    this.#raisePropertyChanged("isResolved");
    this.#raiseDecayChanges();
  }

  #raiseDecayChanges(): void {
    this.#raisePropertyChanged("remainingMs");
    this.#raisePropertyChanged("opacity");
  }

  /** One decay tick is one publication (R15.2). */
  static #publishDecay(this: void, vm: NotificationVM): void {
    nativeTracking?.commit(vm, DECAY);
    vm.#raiseDecayChanges();
  }

  /**
   * Whether this VM arms the lifespan expiry timer at construction.
   * Default: `true` (auto-dismiss on expiry). `ConfirmationVM` overrides this
   * to `false` because it never auto-resolves — avoiding a no-op timer.
   * Called from the constructor; overrides must not read
   * subclass-initialized state.
   */
  protected armsExpiryTimer(): boolean {
    return true;
  }

  /**
   * Called when the lifespan timer fires.
   * Default: auto-dismiss with Approve. The default auto-dismiss is contained:
   * a failure it raises goes to reportUnhandled (ADR-0257). An override is not
   * contained: a failure it raises reaches the scheduler.
   * `ConfirmationVM` overrides to suppress auto-dismiss.
   */
  protected onExpire(): void {
    try {
      operate(null, this, Self.#dismiss);
    } catch (error) {
      reportUnhandled(error);
    }
  }

  /** Resolves with Approve and cancels the timer. Idempotent. */
  protected dismiss(): void {
    operate("dismiss()", this, Self.#dismiss);
  }

  /** Resolves with the given reaction and cancels the timer. Idempotent. */
  protected resolveWith(reaction: NotificationReaction): void {
    operate("resolveWith()", this, Self.#resolveWith, reaction);
  }

  // ── Private ─────────────────────────────────────────────────────────────────

  #computeRemainingMs(): number {
    // A real timer can fire before the clock reaches expiry (ADR-0197). A clock that
    // reads before the start instant counts as the start instant (ADR-0262).
    if (this.#expired) return 0;
    const elapsed = Math.max(0, this.#scheduler.now() - this.#startTime);
    const remaining = this.#lifespanMs - elapsed;
    return remaining > 0 ? remaining : 0;
  }

  /** Keeps the remaining time from the first resolution or disposal. */
  #keepRemainingMs(): void {
    this.#keptRemainingMs ??= this.#computeRemainingMs();
  }

  #onExpire(): void {
    this.#expired = true;
    // No containment here: a failure from an override of onExpire() reaches
    // the scheduler. The default auto-dismiss contains its own failure
    // (ADR-0257).
    this.onExpire();
  }

  // Each resolve path is one publication (R15.2): the native nodes commit where the state is stored, before the hub
  // resolves.

  static #dismiss(this: void, vm: NotificationVM): void {
    // A disposed VM's later resolution paths are inert (DISP-004).
    if (vm.#disposed || vm.#isResolved) return;
    vm.#markResolved();
    // The changes are raised even when the hub refuses (ADR-0257 §2.2). The
    // error still propagates, so a DismissCommand keeps its command route.
    try {
      vm.#hub.resolve(vm.#notification, NotificationReaction.Approve);
    } finally {
      vm.#raiseResolvedChanges();
    }
  }

  static #resolveWith(this: void, vm: NotificationVM, reaction: NotificationReaction): void {
    if (vm.#disposed || vm.#isResolved) return;
    vm.#markResolved();
    vm.#hub.resolve(vm.#notification, reaction);
    vm.#raiseResolvedChanges();
  }

  static #notifyExternalResolve(this: void, vm: NotificationVM): void {
    if (vm.#isResolved) return;
    vm.#markResolved();
    vm.#raiseResolvedChanges();
  }

  /** Stores the resolution, keeps the remaining time and cancels the timers. */
  #markResolved(): void {
    this.#isResolved = true;
    this.#keepRemainingMs();
    nativeTracking?.commit(this, RESOLUTION);
    this.#cancelTimers();
  }

  #cancelTimers(): void {
    this.#timerHandle?.unsubscribe();
    this.#timerHandle = null;
    this.#tickHandle?.unsubscribe();
    this.#tickHandle = null;
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof NotificationVM = NotificationVM;

/** The VM built by {@link NotificationVM.withoutExpiry}; not exported. */
class NoExpiryNotificationVM extends NotificationVM {
  protected override armsExpiryTimer(): boolean {
    return false;
  }

  override get remainingMs(): number {
    return this.lifespanMs;
  }
}
