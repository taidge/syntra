"""Capture the existing workspace test invocation and retain individual libtest outcomes."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

import rust_requirements


ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT/"crates/export/tests/fixtures"
COMMAND = ["cargo", "test", "--locked", "--workspace", "--features", "syntra-frontend/ssr",
           "--color", "never", "--", "--format", "pretty", "--color", "never"]
# Each source must have at least one passing integration test in its own suite.
FIXTURE_TESTS = {
    "strict-logical.docx": ("office_fixture_smoke", "office_standard_roundtrips"),
    **{stem + "." + ext: ("office_fixture_smoke", "office_standard_roundtrips")
       for stem in ("strict", "strict-units") for ext in ("docx", "xlsx", "pptx")},
    "arrays.xlsx": ("external_features", "fixed_arrays_recalculate_members_dependencies_errors_and_scalar_reductions"),
    "colored.xlsx": ("external_features", "worksheet_color_filters_resolve_styles_and_preserve_visibility_on_invalid_rules"),
    "drawing-areas.xlsx": ("xlsx_render_fidelity", "disjoint_areas_clip_drawings_in_sheet_coordinates_across_page_breaks"),
    "dynamic-series.xlsx": ("xlsx_render_fidelity", "dynamic_names_follow_growth_structure_and_order_without_cached_points"),
    "embedded-formulas.pptx": ("pptx_render_fidelity", "embedded_formula_sources_recompute_across_json_edits_and_external_reopen"),
    "external-rich.pptx": ("external_features", "pptx_transition_choices_preserve_navigation_and_distinct_effects"),
    "external-rich.xlsx": ("external_features", "external_xlsx_imports_styles_dimensions_names_validations_chart_and_simple_pivot"),
    "filtered.xlsx": ("external_features", "worksheet_filter_follows_header_and_criteria_through_empty_rows_and_deletions"),
    "formats.pptx": ("external_features", "pptx_static_image_formats_keep_physical_tiles_and_printable_media"),
    "formula-errors.xlsx": ("external_features", "cross_sheet_cycle_exports_readable_error_caches_without_losing_formulas"),
    "functions-1900.xlsx": ("external_features", "function_catalog_and_cached_results_match_independent_examples"),
    "functions-1904.xlsx": ("external_features", "function_catalog_and_cached_results_match_independent_examples"),
    "patterns.pptx": ("external_features", "pattern_backgrounds_preserve_inheritance_and_reject_invalid_paint"),
    "gradients.pptx": ("external_features", "gradient_backgrounds_reject_bad_input_without_losing_hard_stops"),
    "grouped-1900.xlsx": ("xlsx_render_fidelity", "date_groups_recompute_across_the_leap_day_boundary"),
    "grouped-1904.xlsx": ("external_features", "worksheet_date_groups_use_calendar_defaults_and_reject_invalid_filters"),
    "index-series.xlsx": ("xlsx_render_fidelity", "index_and_union_keep_each_area_owner_after_edits_copy_and_deletion"),
    "label-positions.pptx": ("pptx_render_fidelity", "chart_labels_inherit_per_attribute_and_refresh_linked_formats"),
    "linked-series.xlsx": ("xlsx_render_fidelity", "linked_series_follow_stable_owners_and_never_retarget_a_deleted_range"),
    "maps.pptx": ("external_features", "pptx_color_roles_survive_reset_layout_switch_and_theme_edits"),
    "media-turns.pptx": ("pptx_render_fidelity", "media_and_chart_orientation_round_trip"),
    "merged-bands.pptx": ("pptx_render_fidelity", "fully_merged_bands_keep_all_owners_after_export"),
    "named-series.xlsx": ("xlsx_render_fidelity", "named_series_resolve_scopes_after_copy_retarget_and_delete"),
    "nested-geometry.pptx": ("pptx_render_fidelity", "group_transforms_round_trip_without_rewriting_local_geometry"),
    "pages-portrait.pptx": ("external_features", "pptx_pages_keep_identity_inheritance_and_coverage_across_copy_and_reorder"),
    "pages-standard.pptx": ("external_features", "pptx_pages_keep_identity_inheritance_and_coverage_across_copy_and_reorder"),
    "paint-limits.pptx": ("pptx_render_fidelity", "shared_images_keep_independent_alpha_and_text_overflow"),
    "print-default.xlsx": ("xlsx_render_fidelity", "default_print_area_survives_axis_and_sheet_reordering"),
    "ranked-low.xlsx": ("xlsx_render_fidelity", "bottom_percent_recomputes_tied_cutoffs_after_source_edit"),
    "ranked.xlsx": ("external_features", "rank_filter_recomputes_stale_cutoff_and_rejects_invalid_limits"),
    "render-audit.pptx": ("external_features", "pptx_free_text_preserves_level_ownership_inside_groups_and_empty_paragraphs"),
    "report-pivots.xlsx": ("external_features", "filtered_pivots_resolve_field_order_and_follow_column_edits"),
    "review-boundaries.docx": ("docx_revision_import", "paragraph_marks_join_physical_neighbors_inside_cells_and_across_list_levels"),
    "review-edges.docx": ("docx_revision_import", "reviewing_table_terminators_never_joins_cells_or_consumes_surrounding_paragraphs"),
    "review-mixed.docx": ("docx_revision_import", "reviews_mixed_docx_and_reopens_remaining_ranges"),
    "review-transitions.docx": ("docx_revision_import", "review_across_plain_and_numbered_paragraphs_retains_left_layout_and_anchors"),
    "rich-colors.xlsx": ("external_features", "rich_color_runs_survive_roundtrip_edits_and_sparse_filters"),
    "scatter-axes.pptx": ("pptx_render_fidelity", "scatter_workbook_overrides_only_the_edited_series_and_keeps_x_gaps"),
    "scatter-axes.xlsx": ("scatter_axes", "xlsx_scatter_follows_each_source_before_and_after_edit"),
    "schemes.pptx": ("external_features", "pptx_theme_transforms_follow_edits_and_preserve_explicit_colors"),
    "scopes.xlsx": ("external_features", "qualified_local_name_tracks_rename_and_deleted_target_remains_broken"),
    "sparse-structure.xlsx": ("external_features", "xlsx_notes_follow_cells_and_sheet_local_authors"),
    "spill.xlsx": ("external_features", "dynamic_spills_follow_metadata_resize_and_recover_after_reopen"),
    "threads.xlsx": ("external_features", "xlsx_threads_keep_identity_topology_mentions_and_retire_unused_parts"),
    "tiles.pptx": ("external_features", "image_backgrounds_keep_physical_period_and_reject_invalid_placement"),
    "transition-sounds.pptx": ("external_features", "pptx_transition_sound_distinguishes_continue_stop_and_shared_wave"),
    "visibility.xlsx": ("external_features", "hidden_worksheets_retain_their_identity_and_at_least_one_tab_must_remain_visible"),
    "writer-anchors.docx": ("writer_anchors", "page_anchor_reference_simple_override_and_contour_survive_repeated_saves"),
    "writer-citations.docx": ("writer_citations", "notes_follow_their_inline_references_across_repeated_edits"),
    "writer-columns.docx": ("writer_columns", "section_columns_and_inline_breaks_survive_edits_and_repeated_saves"),
    "writer-row-heights.docx": ("docx_typography_regressions", "row_heights_clip_only_wholly_fixed_merges_without_dropping_text"),
    "writer-vertical-tabs.docx": ("docx_typography_regressions", "vertical_tabs_preserve_section_cell_flow_and_row_height"),
    "writer-body-tabs.docx": ("docx_typography_regressions", "body_tabs_reopen_and_share_one_fixed_layout_module"),
    "writer-list-overrides.docx": ("docx_typography_regressions", "mixed_numbering_overrides_survive_review_print_and_resave"),
    "writer-numbering.docx": ("docx_typography_regressions", "decimal_restart_keeps_independent_counters_and_grid_spacing_across_two_saves"),
    "writer-grid.docx": ("writer_grid", "edited_nested_grid_retains_logical_addresses_and_pagination"),
    "writer-pictures.docx": ("writer_pictures", "drawings_stay_in_runs_across_edits_and_page_breaks"),
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def parse(log):
    """Check every suite against its own totals. Never infer success from a missing result."""
    suites = []
    current = None
    for line in log.splitlines():
        header = re.fullmatch(r"\s*Running (.+?) \((.+)\)|\s*(Doc-tests \S+)", line)
        if header:
            assert current is None, "Incomplete Rust test suite"
            current = dict(target=(header[1] or header[3]).replace("\\", "/"), tests={})
            if header[2]:
                current["binary"] = header[2].replace("\\", "/").split("/")[-1]
            continue
        case = re.fullmatch(r"test (.+) \.\.\. (ok|ignored|FAILED)(?:, .*)?", line)
        if case:
            assert current and case[1] not in current["tests"], line
            current["tests"][case[1]] = case[2]
            continue
        total = re.match(r"test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered out;", line)
        if total:
            assert current and int(total[2]) == int(total[4]) == 0, line
            results = list(current["tests"].values())
            assert results.count("ok") == int(total[1]) and results.count("ignored") == int(total[3]), line
            assert len(results) == int(total[1]) + int(total[3])
            suites.append(current)
            current = None
    assert suites and current is None
    return suites


def linked_tests(suites):
    links = {}
    for name, (suite, case) in FIXTURE_TESTS.items():
        target = "tests/" + suite + ".rs"
        results = [s["tests"].get(case) for s in suites if s["target"] == target]
        assert results == ["ok"], (target, case, results)
        links[name] = dict(target=target, test=case, source_sha256=digest(FIXTURES/name))
    return links


# This map is an independent expectation for the producer of each reader
# operation. The actual test name comes from its own output directory.
FRONTEND = "pages::calc::glory_calc::office_history::"
EXPORT = "tests/office_fixture_smoke.rs"
PRODUCERS = {
    "writer_drawings_and_reviews": "writer_anchors writer_boundaries writer_citations writer_columns writer_grid writer_tabs vertical_tabs writer_rows writer_numbering writer_pictures writer_review",
    "writer_tracked_edits_and_sections": "revisions sections",
    "workbook_formulas_and_objects": "arrays drawing_areas formula_errors functions linked_series named_order notes pivot scopes spill threads visibility",
    "worksheet_filters": "color_filter date_groups rank_filter rich_colors worksheet_filter",
    "worksheet_date_systems": "dates",
    "worksheet_value_types": "values",
    "spreadsheet_print_areas": "print_settings",
    "csv_quoted_fields": "fields",
    "chart_workbooks": "chart_labels embedded scatter",
    "office_standard_roundtrips": "chart formula shared_strings timeline strict_units logical_indents extended_properties",
    "presentation_page_inheritance": "pages",
    "presentation_styles_and_backgrounds": "formats gradients local_text maps patterns schemes tiles",
    "presentation_shapes_and_media": "bands geometry media paint",
    "slide_transitions": "sounds transitions",
    "animation_dependencies_and_repeats": "cascade trigger",
    "motion_paths_and_nested_coordinates": "vectors",
    FRONTEND + "relative_validation_after_roundtrip": "rules",
    FRONTEND + "xlsx_axis_history": "layout",
    FRONTEND + "sort_fixed_row_history": "fixed",
    FRONTEND + "sort_insert_history": "sorted",
    FRONTEND + "split_axis_history": "split",
}
BY_CHECK = {check: test for test, checks in PRODUCERS.items() for check in checks.split()}


def producer(case):
    if case["check"] == "vectors" and case["fixture"] in {
        "dependency.pptx", "fraction.pptx", "limited.pptx", "repeat.pptx", "playback.pptx"
    }:
        return "animation_dependencies_and_repeats"
    return BY_CHECK[case["check"]]


def test_target(name):
    return "unittests src/lib.rs" if name.startswith(FRONTEND) else EXPORT


def verify_outputs(folder, suites, outputs):
    """Join all registered outputs and intermediate inputs to the same passing run."""
    assert {item["test"] for item in outputs.values()} == PRODUCERS.keys()
    for name in PRODUCERS:
        assert [s["tests"][name] for s in suites if s["target"] == test_target(name)
                and name in s["tests"]] == ["ok"], name
    registry = json.loads(Path(__file__).with_name("capabilities.json").read_bytes())
    for case in registry:
        filename = case["fixture"]
        test = producer(case)
        assert filename in outputs and outputs[filename]["test"] == test, (case["id"], filename, test)
        source = case["source"]
        if source != "generated" and source not in FIXTURE_TESTS:
            assert source in outputs and outputs[source]["test"] == test, (case["id"], source)
    for filename, item in outputs.items():
        assert Path(filename).name == filename and item["target"] == test_target(item["test"]), filename
        assert digest(folder / filename) == item["sha256"], filename


def collect(folder, stage, suites):
    tests = {name.replace("::", "."): name for name in PRODUCERS}
    assert {p.name for p in stage.iterdir()} == tests.keys(), "Missing or unknown Office test output"
    outputs = {}
    for directory in sorted(stage.iterdir()):
        test = tests[directory.name]
        for path in sorted(directory.iterdir()):
            destination = folder / path.name
            assert path.is_file() and not path.is_symlink() and not destination.exists(), path
            outputs[path.name] = dict(test=test, target=test_target(test), sha256=digest(path))
            path.rename(destination)
        directory.rmdir()
    stage.rmdir()
    verify_outputs(folder, suites, outputs)
    return outputs


def repacked(folder, suites):
    case = "all_office_sources_are_independent_of_zip_layout_and_xml_spelling"
    assert [s["tests"].get(case) for s in suites if s["target"] == "tests/office_package_paths.rs"] == ["ok"]
    names = (Path(__file__).parent/"schema/inputs.txt").read_text().splitlines()
    paths = folder/"repacked"
    assert sorted(p.name for p in paths.iterdir()) == names
    return {name: dict(source_sha256=digest(FIXTURES/name), sha256=digest(paths/name)) for name in names}


def run(folder):
    if not __debug__:
        raise RuntimeError("Rust evidence requires Python assertions")
    folder = folder.resolve()
    folder.mkdir(parents=True, exist_ok=True)
    if any(folder.iterdir()):
        raise FileExistsError(f"Use a fresh Office evidence directory: {folder}")
    stage = folder / "producers"
    stage.mkdir()
    output = folder/"rust-tests.json"
    log = folder/"rust-tests.log"
    inputs = {name: digest(FIXTURES/name) for name in FIXTURE_TESTS}
    report = dict(result="incomplete", command=COMMAND, script_sha256=digest(Path(__file__)),
                  rustc=subprocess.check_output(["rustc", "-vV"], text=True),
                  commit=subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
                  if (ROOT/".git").exists() else None)
    output.write_text(json.dumps(report), encoding="utf8")
    env = os.environ.copy()
    env["SYNTRA_OFFICE_TEST_OUTPUT"] = str(stage)
    (folder/"repacked").mkdir()
    env["SYNTRA_REPACKED"] = str(folder/"repacked")
    with log.open("wb", buffering=0) as stream, subprocess.Popen(
        COMMAND, cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
    ) as child:
        for line in child.stdout:
            stream.write(line)
            sys.stdout.buffer.write(line)
            sys.stdout.buffer.flush()
        status = child.wait()
    if status:
        raise SystemExit(status)
    suites = parse(log.read_text(encoding="utf8"))
    rust_requirements.verify(suites)
    fixtures = linked_tests(suites)
    assert {name: item["source_sha256"] for name, item in fixtures.items()} == inputs, "Rust fixtures changed during the run"
    report["repacked"] = repacked(folder, suites)
    outputs = collect(folder, stage, suites)
    report.update(suites=suites, fixtures=fixtures, outputs=outputs, result="passed", log_sha256=digest(log))
    print("Recorded", len(outputs), "files from", len(PRODUCERS), "passing Office tests")
    output.write_text(json.dumps(report, indent=2), encoding="utf8")
    print("Recorded", sum(len(s["tests"]) for s in suites), "individual Rust results")


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for workspace test evidence")
    run(parser.parse_args().output)
