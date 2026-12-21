"""Registered reactive state, internal phase 1: the reactive graph core.

The package holds nodes and versions, per-thread tracking frames, the settle,
change scopes, the drain, the producer-flush primitive, error states, cycles
and the development bound (``spec/proposals/2026-11-15-registered-reactive-state.md``).
Nothing here is public: the underscore keeps it out of the API baseline until
#2166 renames it to ``vmx.reactive``.
"""
