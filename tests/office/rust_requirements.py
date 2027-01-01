"""Rust regressions required by each group of Office observations."""
from collections import defaultdict

GROUPS = {
    "schema": [
        "strict_upload_preserves_original_and_discloses_transitional_export",
        "extended_properties_follow_one_typed_internal_root_relationship",
        "edited_properties_use_current_sheet_names_and_slide_counts"
    ],
    "sounds": [
        "pptx_transition_sound_distinguishes_continue_stop_and_shared_wave",
        "pptx_transition_sound_rejects_broken_media_without_losing_navigation"
    ],
    "threads": [
        "xlsx_threads_keep_identity_topology_mentions_and_retire_unused_parts",
        "xlsx_threads_reject_orphans_cycles_conflicting_owners_and_invalid_mentions"
    ],
    "notes": [
        "xlsx_notes_follow_cells_and_sheet_local_authors",
        "xlsx_notes_validate_references_and_preserve_drawings"
    ],
    "masters": [
        "pptx_theme_transforms_follow_edits_and_preserve_explicit_colors",
        "pptx_static_image_formats_keep_physical_tiles_and_printable_media",
        "pptx::external_import::media_tests::svg_import_rejects_active_unbounded_and_external_content",
        "pptx::external_import::media_tests::animated_webp_is_not_silently_flattened",
        "pptx_color_roles_survive_reset_layout_switch_and_theme_edits",
        "pptx_color_map_rejects_partial_unknown_and_ambiguous_overrides",
        "pptx_color_map_projects_scheme_gradient_stops_without_mutating_shared_styles",
        "edited_office_downloads_and_copies_deliver_standard_parts",
        "pptx_free_text_preserves_level_ownership_inside_groups_and_empty_paragraphs",
        "pptx_ninth_level_clear_restores_defaults_and_invalid_changes_are_atomic",
        "pptx_master_slot_box_paragraph_and_run_layer_independently",
        "pptx_text_inheritance_rebases_on_switch_preserving_equal_explicit_properties",
        "pages::slides::master_controls::tests::template_edit_tracks_owner_and_ancestor_ids_without_overwriting_other_edits",
        "pptx_nested_layout_preserves_independent_coordinate_spaces_after_edit",
        "pptx_template_objects_share_media_and_keep_local_chart_relationships",
        "pptx_unlisted_layout_keeps_master_decorations_and_embedded_background_images",
        "pptx_template_drawings_follow_layout_visibility_and_copy",
        "image_backgrounds_keep_physical_period_and_reject_invalid_placement",
        "pptx::external_import::media_tests::downsampling_retains_embedded_density_for_tiled_bitmap_consumers",
        "gradient_backgrounds_reject_bad_input_without_losing_hard_stops",
        "pptx_backgrounds_retain_owner_and_explicit_equal_fills",
        "pptx_template_background_media_is_shared_without_repeating_in_slide_json",
        "pptx_master_edits_propagate_only_through_inherited_slots",
        "pptx_master_ownership_rejects_ambiguous_and_dangling_links"
    ],
    "sections": [
        "pptx_sections_reject_stale_members_and_preserve_empty_spans",
        "slides::order::tests::structural_edits_keep_page_spans_and_untyped_fields"
    ],
    "animation": [
        "slides::objects::tests::grouping_preserves_rotated_extents_and_stacking",
        "slides::objects::tests::copies_remap_shared_groups_and_forward_links_in_both_condition_lists",
        "pptx_group_copy_keeps_local_animation_media_and_nested_coordinates",
        "pptx_transition_choices_preserve_navigation_and_distinct_effects",
        "slides::animation::tests::deletion_keeps_shared_groups_and_alternative_conditions",
        "slides::animation::tests::deleting_a_trigger_or_its_parent_drops_the_entire_nested_branch",
        "slides::animation::tests::deletion_propagates_through_long_forward_references_without_recursion",
        "pages::slides::model_tests::animation_edits_preserve_untouched_object_json_and_use_the_last_order",
        "compound_effect_keeps_trigger_and_rejects_dangling_sources",
        "interactive_sequences_remain_siblings_and_lose_only_the_deleted_listener",
        "pptx::animation::tests::vector_line_requires_unambiguous_layout_offsets_and_wide_addition",
        "vectors_roundtrip_as_editable_offsets_with_an_equivalent_path",
        "parent_motion_follows_edited_geometry_and_to_wins_over_by",
        "slides::motion::tests::parent_motion_keeps_precision_across_rotations_and_rejects_collapsed_ancestors",
        "pages::slides::model_tests::grouping_projects_motion_using_the_actual_page_size_and_keeps_child_json",
        "pptx::animation::tests::tighter_repeat_bound_is_selected_without_rounding"
    ],
    "pdf_edits": [
        "pdf_import::tests::ocr_pages_must_match_the_source_and_are_identified_as_reconstructed_text",
        "pdf_saves_use_content_cas_keep_original_history_and_convert_without_mutating_source",
        "handlers::convert::export::tests::pdf_deadline_includes_queue_and_never_abandons_worker_capacity",
        "services::pdf_renderer::tests::published_waits_free_capacity_only_for_success_and_stay_bounded",
        "services::pdf_renderer::tests::completed_prints_keep_slots_until_deferred_profile_removal_even_on_invalid_output",
        "services::pdf_renderer::tests::released_cleanup_slots_promote_only_live_successes_in_publication_order",
        "services::pdf_renderer::tests::queued_prints_keep_order_when_the_head_and_a_later_request_time_out",
        "services::pdf_renderer::tests::stalled_writer_discards_the_first_file_and_reuses_the_document_deadline",
        "services::pdf_renderer::tests::write_receipt_requires_matching_size_file_and_complete_trailer",
        "services::pdf_renderer::tests::saturated_cleanup_bounds_admission_and_retains_workspaces",
        "services::pdf_renderer::tests::deadline_rejects_stalled_browser_before_and_after_output",
        "services::pdf_renderer::tests::truncated_oversized_or_unfinished_output_is_rejected",
        "services::pdf_renderer::tests::streamed_font_keeps_body_and_csp_intact_and_checks_limits_before_writing"
    ],
    "row_heights": ["row_heights_clip_only_wholly_fixed_merges_without_dropping_text"],
    "vertical_tabs": [
        "vertical_tabs_preserve_section_cell_flow_and_row_height",
        "writer::pagination::tests::vertical_columns_charge_each_measured_footnote_to_its_sheet"
    ],
    "rotated_text": ["table_style_flow_resolves_physical_cells_and_exports_direct_directions"],
    "body_tabs": ["body_tabs_reopen_and_share_one_fixed_layout_module"],
    "logical_indents": [
        "character_indents_inherit_per_side_and_reject_non_integer_hundredths",
        "paragraph_direction_cascades_and_mirrors_logical_properties_without_forcing_run_rtl"
    ],
    "fonts": [
        "css_paint_is_converted_to_word_rgb_and_transparent_shading_is_omitted",
        "script_fonts_follow_their_own_style_chain_and_survive_one_edit",
        "cross_run_clusters_keep_base_style_and_scalar_revision_offsets",
        "all_run_partitions_of_marks_flags_and_emoji_preserve_cluster_ownership",
        "grapheme_repair_preserves_hyperlinks_objects_and_paragraph_review",
        "charset_drives_only_hinted_latin_extended_and_ipa_before_and_after_an_edit",
        "changing_only_the_saved_charset_changes_the_selected_face",
        "numbered_paragraphs_share_level_direction_for_decimal_and_chinese_lists"
    ],
    "lists": [
        "decimal_restart_keeps_independent_counters_and_grid_spacing_across_two_saves",
        "review_recounts_native_levels_across_interrupted_series_and_reopen",
        "mixed_numbering_overrides_survive_review_print_and_resave",
        "list_mark_inheritance_and_tab_settings_are_editable_after_resave",
        "splitting_moving_and_merging_lists_keeps_instances_independent"
    ],
    "breaks": [
        "tracked_page_break_is_atomic_with_inserted_and_deleted_text",
        "tracked_break_decisions_keep_other_offsets_and_nested_cell_addresses",
        "reviewed_break_relocates_comments_and_copies_paragraph_formats"
    ],
    "pagination": [
        "invalid_writer_import_preferences_do_not_store_a_file",
        "paragraph_references_follow_ancestry_restarts_and_edits",
        "incompatible_reference_switches_keep_the_diagnosed_cache",
        "if_references_recompute_bookmarked_text_fields_and_quoted_literals",
        "reference_cycles_and_unknown_page_counts_do_not_choose_a_branch",
        "if_cell_addresses_follow_the_nearest_table_and_physical_columns",
        "positional_functions_skip_headers_and_stop_at_the_first_gap",
        "ref_position_uses_the_outer_field_and_rejects_inside_or_missing_targets",
        "long_running_totals_use_the_current_pass_and_exclude_the_current_cell",
        "current_row_and_column_share_the_document_decimal_and_argument_symbols",
        "row_and_column_arguments_are_distinct_from_scalar_cells_and_endpoints",
        "rectangular_and_bookmarked_table_ranges_exclude_the_formula_owner",
        "body_num_pages_keeps_one_offset_and_replaces_only_recognized_caches",
        "deferred_sibling_cannot_skip_a_write_in_an_already_chosen_branch",
        "conditional_sequences_skip_dead_branches_and_resume_after_unpaged_reset",
        "failed_condition_does_not_execute_either_sequence_branch",
        "nested_body_formulas_reflow_without_replaying_sequence_or_child_cache",
        "unsupported_nested_fields_keep_only_outer_cache_and_limit_sibling_depth",
        "sequence_pictures_rebind_after_reordering_and_never_import_stale_numbers",
        "writer::body_fields::tests::sequence_headings_restart_only_the_requested_level_and_repeat_never_advances",
        "docx::fields::field_tests::running_paragraphs_keep_separate_styles_and_field_results",
        "docx::fields::field_tests::running_layout_keeps_tabs_breaks_line_rules_and_logical_indents",
        "writer::pages::tests::body_counts_reflow_until_stable_and_fail_on_a_cycle",
        "pages::writer_surface::tests::body_fields_use_content_indices_and_include_parity_in_totals",
        "pages::writer_surface::tests::parity_sheets_are_physical_pages_without_labels",
        "writer::page_format::tests::field_separators_are_scoped_to_the_document",
        "regional_fallback_precedes_parsing_and_survives_a_change_of_importer",
        "field_symbols_survive_reopen_and_do_not_change_quoted_text",
        "writer::page_format::tests::integer_pictures",
        "writer::page_format::tests::signed_decimal_pictures_round_and_select_sections",
        "writer::page_formula::tests::word_arithmetic_has_bounded_syntax_and_numeric_operands",
        "docx::fields::field_tests::page_arithmetic_controls_branches_and_preserves_integer_format",
        "docx::fields::field_tests::broken_arithmetic_is_not_a_matching_if_operand",
        "writer::page_condition::tests::comparisons_respect_quotes_numbers_and_unicode_wildcards",
        "docx::fields::field_tests::conditional_fields_keep_branches_and_skip_all_caches",
        "docx::fields::field_tests::unsupported_child_falls_back_once_and_depth_is_bounded",
        "docx::fields::field_tests::simple_and_split_pictures_survive_round_trip",
        "docx::fields::field_tests::unknown_picture_retains_instruction_and_uses_decimal_preview",
        "pages::writer_surface::tests::running_parts_follow_measured_sections_and_restarts",
        "test_search_matches_document_content_without_external_index",
        "writer::tests::section_boundaries_and_fields_follow_block_edits",
        "writer::tests::empty_section_keeps_inherited_header_on_surviving_layout",
        "consecutive_page_breaks_keep_section_ownership_and_text_revisions",
        "writer::pages::tests::physical_parity_is_independent_of_displayed_number",
        "writer::pages::tests::section_probe_is_never_returned_when_measurement_fails",
        "writer::pagination::tests::note_cut_renders_each_table_only_in_its_own_fragment",
        "writer::pagination::tests::note_table_cut_keeps_merges_whole_and_repeats_only_the_header",
        "writer::pagination::tests::merged_note_header_resumes_only_in_the_first_group",
        "writer::pagination::tests::only_fragmented_merges_gain_interior_row_probes",
        "writer::pagination::tests::oversized_body_merge_keeps_rowspans_between_actual_page_breaks",
        "writer::pagination::parallel::tests::only_oversized_cells_expand_and_line_starts_use_the_correct_column",
        "writer::pagination::parallel::tests::inner_tail_follows_tallest_active_cell_without_reserving_space_in_adjacent_tables",
        "edited_nested_grid_retains_logical_addresses_and_pagination",
        "writer::pagination::tests::repeated_header_has_one_logical_footnote_probe",
        "writer::pagination::tests::table_pagination_keeps_overlapping_merges_in_one_group",
        "writer::pagination::body::tests::ordinary_batches_follow_source_boundaries_and_recheck_tall_paragraphs",
        "writer::pagination::tests::late_continuations_have_the_same_bounded_marker_budget",
        "heading_fallback_preserves_weight_and_sizes_across_saves",
        "missing_heading_style_preserves_defaults_and_defined_heading_keeps_overrides",
        "keep_next_inherits_and_direct_false_survives_resave",
        "missing_or_oversized_footnote_measurements_never_return_the_draft",
        "measured_picture_layout_skips_plain_pages_and_never_returns_a_probe",
        "measured_picture_origins_follow_probe_ids_and_reject_ambiguous_links"
    ],
    "columns": [
        "writer::pagination::tracks::tests::measured_grids_wait_for_the_tail_and_share_only_the_last_sheet",
        "section_columns_and_inline_breaks_survive_edits_and_repeated_saves",
        "mixed_column_break_paragraphs_survive_text_edits_and_two_saves",
        "plain_writer_preserves_distinct_page_and_column_breaks",
        "invalid_section_columns_are_located_and_never_serialized",
        "unequal_automatic_flow_uses_measured_tracks_and_keeps_widths",
        "continuous_columns_use_the_same_physical_sheet_until_a_page_boundary",
        "mixed_column_turns_wait_for_wrapping_but_hard_page_breaks_stay_fixed",
        "continuous_single_columns_use_the_same_cursor_as_adjacent_multi_columns",
        "forced_breaks_use_the_whole_grid_when_widths_or_gaps_vary",
        "next_column_shares_only_the_remaining_tracks_of_the_current_page",
        "writer::pagination::tracks::tests::a_forced_turn_stays_in_place_after_balancing_and_reserving_a_tail",
        "writer::pagination::tracks::tests::balanced_height_matches_all_legal_splits_of_five_lines"
    ],
    "anchors": [
        "writer::placement::tests::wrapped_drawings_stay_visible_in_the_reader_and_project_only_on_paper",
        "html_page_containers_only_wrap_pages_with_paper_relative_drawings",
        "page_anchor_reference_simple_override_and_contour_survive_repeated_saves",
        "reject_malformed_anchor_points_and_excessive_or_flat_contours"
    ],
    "pictures": [
        "drawings_stay_in_runs_across_edits_and_page_breaks",
        "picture_crop_and_anchor_errors_are_explicit"
    ],
    "citations": [
        "floating_note_images_retain_geometry_and_report_unsupported_positions",
        "notes_follow_their_inline_references_across_repeated_edits",
        "note_revisions_use_part_local_ids_links_and_independent_decisions",
        "writer::revisions::tests::note_tracking_follows_relocated_references_and_merged_paragraphs",
        "note_fields_share_bookmarks_but_not_sequence_counters_or_caches",
        "unsupported_note_fields_keep_one_result_and_report_the_part",
        "note_tables_keep_nested_cells_and_local_relationships",
        "writer::table::edit::tests::table_edit_preserves_owners_through_crossing_inserts_and_deletes",
        "writer::table::edit::tests::table_edit_split_preserves_blocks_and_styles_without_copying_text",
        "writer::table::edit::tests::table_edit_respects_omissions_and_rejects_partial_rectangles",
        "writer::table::edit::tests::table_edit_rejects_missing_targets_empty_axes_and_unbounded_expansion",
        "section_and_page_restarts_are_distinct_from_reference_ids",
        "note_start_is_unsigned_short_but_the_counter_keeps_growing",
        "special_note_formats_survive_edits_on_both_sides_of_their_limits",
        "counter_labels_match_icu_for_all_locales",
        "locale_selection_distinguishes_script_region_and_extensions",
        "missing_ordinal_spelling_warns_only_for_the_affected_reference",
        "adlam_note_length_and_gemination_marks_survive_reopen_and_print",
        "regional_note_numbers_follow_run_and_document_languages_after_reopen",
        "localized_note_words_follow_the_reference_run_and_inherit_document_changes",
        "spelling_and_ordinal_boundaries_use_the_counter_language",
        "custom_patterns_format_a_single_counter_and_escape_print_output",
        "custom_note_pattern_roundtrips_with_an_explicit_preview_warning",
        "long_note_sequences_respect_symbol_limits_and_bound_output",
        "missing_and_repeated_note_references_are_rejected"
    ],
    "grid": [
        "edited_nested_grid_retains_logical_addresses_and_pagination",
        "invalid_docx_merges_cannot_hide_content_or_change_ownership",
        "native_grid_rejects_overlaps_gaps_and_rows_past_the_end"
    ],
    "native": [
        "native_json_roundtrips_preserve_references_and_isolate_edits",
        "pages::whiteboard::model_tests::paths_preserve_subpixel_vertices_closing_edges_and_single_taps"
    ],
    "text": [
        "inline_changes_and_breaks_are_resolved_before_text_rendering",
        "table_and_list_boundaries_follow_the_selected_view",
        "a_stale_revision_must_not_export_a_guess"
    ],
    "transitions": [
        "review_across_plain_and_numbered_paragraphs_retains_left_layout_and_anchors"
    ],
    "edges": [
        "reviewing_table_terminators_never_joins_cells_or_consumes_surrounding_paragraphs"
    ],
    "boundaries": [
        "paragraph_marks_join_physical_neighbors_inside_cells_and_across_list_levels",
        "comment_endpoints_follow_ordinary_edits_and_reviewed_unicode_replacements"
    ],
    "writer": [
        "writer::revisions::review::tests::single_review_rebases_unicode_replacement_and_preserves_deleted_style",
        "writer::revisions::review::tests::whole_paragraph_review_moves_nested_marks_and_body_anchors",
        "writer::revisions::review::tests::paragraph_mark_decisions_rebase_changes_across_a_join",
        "reviews_mixed_docx_and_reopens_remaining_ranges"
    ],
    "spills": [
        "calc::spill::tests::spill_references_resize_across_sheets_and_recover_without_cached_constants",
        "calc::spill::tests::sequence_respects_merges_bounds_fixed_matrices_and_budgets",
        "dynamic_spills_follow_metadata_resize_and_recover_after_reopen",
        "dynamic_spills_keep_absolute_and_quoted_operands_on_export",
        "pages::calc::glory_calc::calculation::tests::dynamic_spills_are_worker_results_and_never_persist_as_blockers"
    ],
    "pivots": [
        "filtered_pivots_resolve_field_order_and_follow_column_edits",
        "filtered_pivots_do_not_silently_widen_invalid_selections",
        "filtered_pivots_keep_type_identity_when_cache_order_changes",
        "pages::calc::glory_calc::tests::filtered_pivot_refresh_extends_all_reports_atomically_with_undo"
    ],
    "labels": [
        "label_positions_follow_points_and_pie_angles",
        "chart_labels_inherit_per_attribute_and_refresh_linked_formats"
    ],
    "embedded": [
        "nested_names_follow_scope_and_both_index_endpoints_after_roundtrip",
        "pages::calc::glory_calc::snapshot_merge_regressions::named_index_history_rebases_independent_area_owners",
        "nested_names_bound_cycles_fanout_and_missing_scopes",
        "dynamic_chart_name_rejects_invalid_edits_without_partial_refresh",
        "dynamic_index_and_offset_share_sheet_edits_with_aggregates_and_charts",
        "embedded_formula_sources_recompute_across_json_edits_and_external_reopen",
        "embedded_dynamic_names_expand_and_contract_after_reopen",
        "embedded_ranges_override_stale_chart_caches_without_affecting_other_charts",
        "unavailable_workbooks_and_overwide_ranges_use_caches_with_diagnostics"
    ],
    "series": [
        "index_and_union_keep_each_area_owner_after_edits_copy_and_deletion",
        "cross_sheet_name_bounds_are_checked_before_cell_access",
        "pages::calc::glory_calc::snapshot_merge_regressions::named_index_history_rebases_independent_area_owners",
        "dynamic_names_follow_growth_structure_and_order_without_cached_points",
        "dynamic_names_reject_unsupported_expressions_and_charge_bound_scans",
        "reordered_named_series_ignore_stale_cache_and_follow_the_definition",
        "named_series_resolve_scopes_after_copy_retarget_and_delete",
        "named_series_cannot_bypass_chart_expansion_limits",
        "unresolved_local_chart_names_never_retreat_to_global_or_cached_values",
        "linked_series_follow_stable_owners_and_never_retarget_a_deleted_range",
        "mixed_literal_series_and_cross_sheet_bindings_keep_their_positions",
        "pages::calc::glory_calc::snapshot_merge_regressions::cross_sheet_chart_history_moves_only_the_referenced_coordinates",
        "pages::calc::glory_calc::snapshot_merge_regressions::linked_chart_rebases_two_sources_and_undo_keeps_the_other_users_change"
    ],
    "scatter": [
        "chart_render::tests::scatter_extent_includes_later_series_and_gaps_break_lines",
        "xlsx_scatter_follows_each_source_before_and_after_edit",
        "scatter_workbook_overrides_only_the_edited_series_and_keeps_x_gaps",
        "pptx_scatter_preserves_pairs_and_sparse_positions_in_workbook"
    ]
}


def verify(suites):
    statuses = defaultdict(list)
    for suite in suites:
        for name, status in suite["tests"].items():
            statuses[name].append(status)
    errors = [f"{group}/{name}: {statuses[name] or 'missing'}"
              for group, names in GROUPS.items() for name in names
              if statuses[name] != ["ok"]]
    if errors:
        raise ValueError("Expected one passing Rust test per requirement\n" + "\n".join(errors))
    return GROUPS
