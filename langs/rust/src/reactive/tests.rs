//! Unit tests of registered reactive state. The graph-core files port the
//! phase-1 prototype files (`settle`, `errors`, `tracking`,
//! `attack-r1-cycles`, `attack-r2-cycles`, `attack-r1-memo`,
//! `attack-r2-memo`) and the TypeScript phase-1 cases at graph level, through
//! a test view-model. The phase-2 files (`registration`, `activation`,
//! `containers`) port `state`, `activation` and `rules` through
//! `vm.reactive()`. The phase-3a files (`native`, `producer`, `operations`)
//! test the native nodes, producer order and library operations of the
//! view-model classes, with native tracking on. Each test names the rules it
//! checks.

/// Clones the named handles into a closure: `with!(a, b => move || ...)`.
macro_rules! with {
    ($($name:ident),* => $body:expr) => {{
        $(let $name = $name.clone();)*
        $body
    }};
}

mod activation;
mod change;
mod containers;
mod cycles;
mod drain;
mod errors;
mod memo;
mod native;
mod operations;
mod producer;
mod registration;
mod settle;
pub(crate) mod support;
mod tracking;
