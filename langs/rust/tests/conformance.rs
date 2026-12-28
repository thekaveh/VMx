mod conformance {
    mod aggregate_change_stream;
    mod aggregate_vm;
    mod async_resource_clone_outside_lock;
    mod async_resource_completion;
    mod async_resource_vm;
    mod async_value;
    mod auto_construct_during_constructing;
    mod background_child_settle;
    mod background_rollback_compensation;
    mod baseline_members;
    mod bounded_wait;
    mod builder_population;
    mod builders;
    mod capabilities;
    mod change_set;
    mod child_transition_helper;
    mod choice_state;
    mod collection_changed_stream;
    mod collection_failing_local_subscriber;
    mod collection_failing_subscriber_steps;
    mod collection_lookup_clones;
    mod collections;
    mod command_blocked_reason;
    mod command_decorators;
    mod command_ext;
    mod command_status_trigger;
    mod command_with_parameter;
    mod commands;
    mod component_vm;
    mod composite_reconcile;
    mod composite_selection_disposal;
    mod composite_vm;
    mod confirmation_async_inner;
    mod construct_start_race;
    mod construct_walk_membership;
    mod container_disposal_wait_cycle;
    mod container_hook_disposal;
    mod container_members;
    mod container_membership_index;
    mod cross_thread_membership;
    mod current_selector_live_membership;
    mod delayed_task;
    mod derived_properties;
    mod destruct_start_race;
    mod dialogs;
    mod dictionary_duplicate_add;
    mod dictionary_hash_lookup;
    mod dictionary_key_view_order;
    mod dictionary_key_views_read_only;
    mod dictionary_remove_replace_positions;
    mod discriminator;
    mod disposed_child_walks;
    mod drop_panic_publication;
    mod drop_reentry;
    mod expandable;
    mod failed_population_cleanup;
    mod filtered_composite;
    mod form_approval_admission;
    mod form_approval_completion;
    mod form_approval_subscription;
    mod form_approval_update_queue;
    mod form_cross_thread_preparation;
    mod form_error_streams;
    #[cfg(debug_assertions)]
    mod form_failed_queue_send;
    mod form_failure_atomic_updates;
    mod form_model_hub_publication;
    mod form_nested_update_notifications;
    // Every case here observes the wait-for graph through a test seam.
    #[cfg(feature = "test-seams")]
    mod form_publication_wait_cycle;
    mod form_reader_consistency;
    mod form_reset;
    mod form_strict_only_dirty_comparisons;
    mod form_unscoped_delivery;
    mod forms;
    mod forwarding;
    mod group_vm;
    mod hierarchical;
    mod hierarchical_batch;
    mod hierarchical_disposed_node;
    // Every case here observes the wait-for graph through a test seam.
    #[cfg(feature = "test-seams")]
    mod hierarchical_materialization_wait_cycle;
    mod hierarchical_materialized_read;
    mod hub_collection_changes;
    mod hub_disposal_during_publication;
    // Every case here observes the wait-for graph through a test seam.
    mod container_add_owner_cycle;
    #[cfg(feature = "test-seams")]
    mod hub_membership_wait_cycle;
    mod inline_dispose_cascade;
    mod item_clone_reentry;
    mod keyed_composite;
    mod leaf_hook_disposal;
    mod lifecycle;
    mod localization;
    mod member_registration_refusals;
    mod message_hub;
    mod message_names;
    mod message_recorder;
    mod modeled_crud;
    // Every case here observes the wait-for graph through a test seam.
    #[cfg(feature = "test-seams")]
    mod multi_dictionary_delivery_wait_cycle;
    mod multi_dictionary_events;
    mod nested_structural_publication;
    // The notifications sub-package is a Cargo feature (ADR-0211).
    #[cfg(feature = "notifications")]
    mod notifications;
    mod null_services;
    // Every case here pauses a batch with a test-only probe (#1924).
    #[cfg(feature = "test-seams")]
    mod observable_list_batch_threading;
    mod observable_list_events;
    mod observable_list_replace_all;
    mod owned_resources;
    mod paged_composition_notifications;
    mod post_dispose_modeled_assignment;
    mod property_change;
    mod read_clone_outside_lock;
    mod read_only_list_construction;
    // Every case here observes the wait-for graph through a test seam.
    #[cfg(feature = "test-seams")]
    mod recompute_wait_cycle;
    mod reconstruct_command_parity;
    mod reconstruct_failure_channel;
    mod reconstruct_settle;
    mod reverse_destruct_order;
    mod search_filter;
    mod selection_set;
    mod selection_transactions;
    // Every case here observes the wait-for graph through a test seam.
    #[cfg(feature = "test-seams")]
    mod serviced_collection_wait_cycle;
    // Every case here observes the wait-for graph through a test seam.
    #[cfg(feature = "test-seams")]
    mod settled_delivery_wait;
    mod stream_wait_cycle;
    mod subscribe_value;
    mod support;
    mod threading;
    mod token_clone_reentry;
    mod token_fetch_failure;
    mod token_load_terminal;
    // Every case here observes the wait-for graph through a test seam.
    #[cfg(feature = "test-seams")]
    mod token_pager_wait_cycle;
    mod token_paging_cleanup_item;
    mod token_paging_failing_subscriber_steps;
    mod token_refresh_cursor;
    mod token_restore_reset;
    mod tree_selection;
    mod tree_utils;
    mod user_equality_reentry;
    mod value_stream;
    mod vm_collection_move;
    mod walk_foreground_resumption;
}
