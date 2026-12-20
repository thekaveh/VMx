//! Unit tests of registered reactive state. The graph-core files port the
//! phase-1 prototype files (`settle`, `errors`, `tracking`,
//! `attack-r1-cycles`, `attack-r2-cycles`, `attack-r1-memo`,
//! `attack-r2-memo`) and the TypeScript phase-1 cases at graph level, through
//! a test view-model. The phase-2 files (`registration`, `activation`,
//! `containers`) port `state`, `activation` and `rules` through
//! `vm.reactive()`. Each test names the rules it checks.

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
mod registration;
mod settle;
mod support;
mod tracking;
