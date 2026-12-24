//! The high-rate series recipe of `state-reactive-helpers.md` (#1711). No conformance ID.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use vmx::{DelayedTask, EventSubscription, ObservableList, Scheduler, VirtualTimeScheduler};

// docs-snippet:start rust-high-rate-series
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    step: u64,
    value: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bucket {
    step: u64,
    min: f64,
    max: f64,
    last: f64,
}

/// Appends one arriving chunk in one batch: one reset, at most one `Count`.
fn ingest(points: &ObservableList<Point>, chunk: &[Point]) {
    points.batch_update(|| chunk.iter().for_each(|point| points.push(*point)));
}

/// At most `count` buckets, each with the minimum, maximum and last value.
fn bucket_series(points: &[Point], count: usize) -> Vec<Bucket> {
    let size = points.len().div_ceil(count.max(1)).max(1);
    points
        .chunks(size)
        .map(|chunk| Bucket {
            step: chunk[0].step,
            min: chunk.iter().map(|p| p.value).fold(f64::INFINITY, f64::min),
            max: chunk
                .iter()
                .map(|p| p.value)
                .fold(f64::NEG_INFINITY, f64::max),
            last: chunk[chunk.len() - 1].value,
        })
        .collect()
}

/// Draws at most once per interval, from the latest list, after a change.
/// Rust streams have no time operators, so a `DelayedTask` samples the
/// reset signal. Keep both returned values for the life of the view.
fn draw_sampled(
    points: &ObservableList<Point>,
    interval: Duration,
    buckets: usize,
    scheduler: impl Scheduler,
    draw: impl Fn(Vec<Bucket>) + Send + Sync + 'static,
) -> (DelayedTask, EventSubscription) {
    let task = DelayedTask::new(scheduler);
    let (sampler, list, draw) = (task.clone(), points.clone(), Arc::new(draw));
    let subscription = points.reset().subscribe(move |_| {
        // A second `schedule` restarts the delay (DLY-002): schedule only when idle.
        if !sampler.is_pending() {
            let (list, draw) = (list.clone(), Arc::clone(&draw));
            sampler.schedule(interval, move || {
                draw(bucket_series(&list.to_vec(), buckets))
            });
        }
    });
    (task, subscription)
}
// docs-snippet:end rust-high-rate-series

#[test]
fn draws_at_most_once_per_interval_and_keeps_the_extremes() {
    let scheduler = VirtualTimeScheduler::new();
    let points = ObservableList::<Point>::new(1);
    let draws = Arc::new(Mutex::new(Vec::new()));
    let (sink, clock) = (Arc::clone(&draws), scheduler.clone());
    let _sampler = draw_sampled(&points, ms(100), 500, scheduler.clone(), move |view| {
        sink.lock().unwrap().push((clock.now().as_millis(), view))
    });
    let value = |step| match step {
        4_321 => 10.0,
        7_777 => -10.0,
        _ => (step as f64 / 50.0).sin(),
    };

    points.batch_update(|| {}); // An empty batch sends no reset and draws nothing.
    scheduler.advance_by(ms(5));
    for batch in 0..100 {
        let chunk: Vec<Point> = (batch * 100..batch * 100 + 100)
            .map(|step| Point {
                step,
                value: value(step),
            })
            .collect();
        ingest(&points, &chunk);
        scheduler.advance_by(ms(10));
    }
    scheduler.advance_by(ms(200));

    let draws = draws.lock().unwrap();
    let times: Vec<u128> = draws.iter().map(|(at, _)| *at).collect();
    // A draw due at 105 ms runs before the batch of 105 ms.
    assert_eq!(times, [105, 205, 305, 405, 505, 605, 705, 805, 905, 1_005]);
    let last = &draws[draws.len() - 1].1;
    let min = last.iter().map(|b| b.min).fold(f64::INFINITY, f64::min);
    let max = last.iter().map(|b| b.max).fold(f64::NEG_INFINITY, f64::max);
    assert_eq!(
        (points.len(), last.len(), min, max),
        (10_000, 500, -10.0, 10.0)
    );
    assert_eq!(last[499].last, value(9_999));
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}
