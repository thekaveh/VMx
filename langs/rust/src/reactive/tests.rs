//! Unit tests of registered reactive state. The graph-core files port the
//! phase-1 prototype files (`settle`, `errors`, `tracking`,
//! `attack-r1-cycles`, `attack-r2-cycles`, `attack-r1-memo`,
//! `attack-r2-memo`) and the TypeScript phase-1 cases at graph level, through
//! a test view-model. The phase-2 files (`registration`, `activation`,
//! `containers`) port `state`, `activation` and `rules` through
//! `vm.reactive()`. The phase-3a files (`native`, `producer`, `operations`)
//! test the native nodes, producer order and library operations of the
//! view-model classes, with native tracking on. The phase-3b files
//! (`library`, `notifications`, `refusals`, `interop`) test them for the
//! other library classes, and `read()` with its announcement nodes. The
//! phase-4 files (`commands`, `command_wrappers`) port `commands` and the
//! command cases of the `fix` and `attack` files, with tracked predicates on:
//! the frames, the raise nodes, the executions, the helpers, the combinators
//! and the library commands. The phase-5 files (`members`, `member_walks`)
//! port `members` and test the members of an owner: their registration,
//! lifecycle, activation and walks.
//! The phase-6 files (`reactions`, `sequences`, `disposal`, `reentrancy`)
//! port `reactions`, `dispose`, `fix-r2` and the `attack` files on lifecycle,
//! dispose and re-entrancy: the reactions and the sequences around them.
//! The phase-8 file (`diagnostics`) ports `diagnostics` and the report cases
//! of the `fix` and `attack` files: the development reports and checks. The
//! report of an equal key is in `keyed_tests`.
//! The phase-9 file (`threading`) has the drain gate; the prototype has no such
//! case.
//! Each test names the rules it checks.

/// Clones the named handles into a closure: `with!(a, b => move || ...)`.
macro_rules! with {
    ($($name:ident),* => $body:expr) => {{
        $(let $name = $name.clone();)*
        $body
    }};
}

mod activation;
mod change;
mod command_wrappers;
mod commands;
mod containers;
mod cycles;
mod diagnostics;
mod disposal;
mod drain;
mod errors;
mod interop;
mod library;
mod member_walks;
mod members;
mod memo;
mod native;
#[cfg(feature = "notifications")]
mod notifications;
mod operations;
mod producer;
mod reactions;
mod reentrancy;
mod refusals;
mod registration;
mod sequences;
mod settle;
pub(crate) mod support;
mod threading;
mod tracking;
