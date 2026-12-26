//! A test per suite file.

/// A test per suite file, named for it, `boundary.tsv` by `boundary_tsv`, so that libtest runs them in parallel, and
/// `TESTS`, their names.
macro_rules! suites {
    ($($test:ident),+ $(,)?) => {
        /// The name of the test of each suite file.
        pub(super) const TESTS: &[&str] = &[$(stringify!($test)),+];

        $(
            #[doc = concat!("Every case of the suite file `", stringify!($test), "` names passes.")]
            ///
            /// # Errors
            ///
            /// If the suite file cannot be read, has no case to run, or a case fails or disagrees with another.
            #[test]
            fn $test() -> Result<(), String> {
                run_file(stringify!($test))
            }
        )+
    };
}

use super::run_file;

suites!(
    add_font_again_tsv,
    add_font_limits_tsv,
    add_font_malformed_tsv,
    add_font_tsv,
    add_font_unsupported_tsv,
    annotation_appearance_tsv,
    annotation_info_tsv,
    annotation_invalid_tsv,
    annotation_link_tsv,
    annotation_markup_tsv,
    annotation_not_implemented_tsv,
    annotation_note_tsv,
    annotation_properties_tsv,
    annotation_rotated_tsv,
    annotation_saved_tsv,
    annotation_set_info_tsv,
    annotation_shapes_tsv,
    annotation_unsupported_tsv,
    blocks_tsv,
    bookmarks_tsv,
    boundary_tsv,
    catalog_tsv,
    close_tsv,
    convert_tsv,
    create_tsv,
    draw_font_blocks_tsv,
    draw_font_fallback_tsv,
    draw_font_glyphs_tsv,
    draw_font_layout_tsv,
    draw_font_saved_tsv,
    draw_font_scripts_tsv,
    draw_font_subset_tsv,
    draw_image_tsv,
    draw_opacity_tsv,
    draw_pages_tsv,
    draw_path_tsv,
    draw_text_tsv,
    dropped_warnings_tsv,
    encryption_tsv,
    field_delete_tsv,
    field_info_tsv,
    field_kind_tsv,
    field_scripts_tsv,
    fields_tree_tsv,
    fields_tsv,
    has_changes_tsv,
    header_version_tsv,
    image_tsv,
    impose_tsv,
    info_tsv,
    insert_blank_page_tsv,
    insert_pages_tsv,
    object_tsv,
    open_tsv,
    page_count_tsv,
    page_id_tsv,
    page_tsv,
    protect_tsv,
    redact_tsv,
    render_tsv,
    rotation_tsv,
    save_tsv,
    scale_by_tsv,
    search_tsv,
    set_boundary_tsv,
    set_value_checkbox_tsv,
    set_value_choice_tsv,
    set_value_invalid_tsv,
    set_value_max_len_tsv,
    set_value_radio_tsv,
    set_value_saved_tsv,
    set_value_text_tsv,
    set_value_unsupported_tsv,
    sign_certification_tsv,
    sign_errors_tsv,
    sign_tsv,
    signatures_tsv,
    split_tsv,
    stamp_anchor_tsv,
    stamp_artifact_tsv,
    stamp_bates_tsv,
    stamp_degrees_tsv,
    stamp_fonts_tsv,
    stamp_image_tsv,
    stamp_opacity_tsv,
    stamp_pages_tsv,
    stamp_progress_tsv,
    stamp_refused_tsv,
    stamp_text_tsv,
    stamp_under_tsv,
    stream_data_tsv,
    text_tsv,
    user_space_matrix_tsv,
    version_tsv,
    warnings_tsv,
);
