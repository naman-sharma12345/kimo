//! RV-2: one build identity used by the MCP server (initialize + kimo_info), saved project files and export reports.
use serde_json::{json, Value};

/// Semver of this build (workspace version): year.month.fix, e.g. 26.11.0.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The release's name: a star, a new one each release in alphabetical order (Altair, Capella, Deneb, Lyra, Mira, Orion,
/// Rigel, Sirius, Vega). Fix releases in the same month keep the month's name.
pub const CODENAME: &str = "Altair";
/// Short git commit the binary was built from, "-dirty" when the work tree had uncommitted changes, "unknown" outside a git checkout.
pub const COMMIT: &str = env!("KIMO_GIT_COMMIT");
/// Highest supported saved project schema. Old engines must refuse files
/// containing new features they would otherwise silently misrender.
pub const SCHEMA_VERSION: u32 = 39;
/// Ordinary files remain v2-compatible. Opt-in features use explicit reader gates.
pub const BASE_SCHEMA_VERSION: u32 = 2;

pub(crate) fn project_schema_version(project: &crate::model::Project) -> u32 {
    if crate::ext::verified_op1a_source::has_aaf_picture_dissolves(project) { return 39; }
    if crate::ext::aaf_tools::verified_external_edit::has_project(project) { return 38; }
    if crate::ext::verified_op1a_source::has_picture_dissolves(project) { return 37; }
    if crate::ext::verified_op1a_source::has_project(project) { return 36; }
    if project.surround_mix.as_ref().is_some_and(|g|g.uses_spectral_repair()) { return 35; }
    if crate::ext::verified_dng::has_project(project) { return 34; }
    if crate::av_link::managed_recorder_crossfade_has(project)
        || crate::ext::verified_dpx::has_project(project) { return 33; }
    if crate::render::original_vfr::has_timewarp_project(project) { return 32; }
    if crate::render::original_vfr::has_aperture_project(project) { return 31; }
    if crate::render::original_vfr::has_hlg_project(project) { return 30; }
    if crate::render::original_vfr::has_highbit_project(project) { return 29; }
    if crate::render::original_vfr::has_retimed_project(project)
        || crate::vfx_graph::project_has_sequence_plate_insert(project) { return 28; }
    if crate::av_link::managed_retained_availability_has(project)
        || crate::render::original_vfr::has_creative_project(project)
        || crate::vfx_graph::project_has_soft_plate_insert(project) { return 27; }
    if crate::render::original_vfr::has_managed_project(project)
        || crate::av_link::managed_native_recorder_has(project)
        || crate::vfx_graph::project_has_bilinear_plate_insert(project) { return 26; }
    if project.editorial.multicams.values().any(|g| !g.native_audio_angles.is_empty())
        || crate::render::original_vfr::has_project(project)
        || crate::vfx_graph::project_has_plate_insert(project)
        || crate::ext::flat_exr_aux::project_has_crypto_shot(project) { return 25; }
    if crate::audio::native_pcm::schema_has(project) { return 24; }
    if crate::vfx_graph::project_has_multi_plane_roto(project) { return 23; }
    if crate::vfx_graph::project_has_multi_backing(project) { return 22; }
    if crate::color::view_video::project_uses_pinned_ocio_hlg(project) { return 21; }
    if crate::proxy::verified::has_vfr(project) { return 21; }
    if crate::audio::tempo::project_has(project) { return 20; }
    if project.surround_mix.as_ref().is_some_and(|g| g.uses_pitch_conform()) || crate::proxy::verified::has_verified(project) { return 20; }
    if crate::color::view_video::project_uses_pinned_ocio_pq(project) { return 19; }
    if crate::vfx_graph::projective_roto::project_has_shapes(project) { return 19; }
    if crate::color::view_video::project_uses_pinned_ocio(project) { return 18; }
    if crate::vfx_graph::projective_roto::project_has_feather(project) { return 18; }
    if crate::reverse_picture::project_has(project) || crate::vfx_graph::project_has_compound_roto(project) { return 17; }
    if project.surround_mix.as_ref().is_some_and(|g|g.uses_tape_conform()) || crate::vfx_graph::project_has_poisson_patch(project) || crate::sequence::has_mixed_rates(project) || crate::vfx_graph::project_has_roto_resample(project) { return 16; }
    if project.surround_mix.as_ref().is_some_and(|g|g.uses_spatial()) || crate::vfx_graph::project_has_projective_roto(project) { return 15; }
    if crate::audio::crossfade::project_has_edge_laws(project) || crate::vfx_graph::project_has_closed_form_matte(project) { return 14; }
    if project.surround_mix.as_ref().is_some_and(|g|g.uses_multiband()) || crate::tracked_temporal_denoise::project_has_effect(project) || crate::sequence::pins::has_portable(project) { return 13; }
    if project.surround_mix.as_ref().is_some_and(|g|g.uses_waveform_repair()) || crate::ext::flat_exr_aux::project_has_motion(project) { return 12; }
    if !project.editorial.pinned_media.is_empty() || project.surround_mix.as_ref().is_some_and(|g|g.uses_convolution()) || crate::ext::flat_exr_aux::project_has_crypto(project) || crate::sequence::controls::has_controls(project) { return 11; }
    if !project.editorial.sequence_versions.is_empty() || crate::ext::flat_exr_aux::project_has_binding(project) { return 10; }
    if !project.editorial.pinned_sequence_inputs.is_empty() || project.surround_mix.as_ref().is_some_and(|g|g.uses_noise_restore()) { return 9; }
    if crate::ext::st_map::project_has_st_map(project) { return 8; }
    if crate::scene3d::physical_shutter::project_has_physical_shutter(project)
        || crate::scene3d::aux::project_has_advanced_aux_features(project) { return 7; }
    if project.surround_mix.as_ref().is_some_and(|g|g.uses_dynamics()) { return 6; }
    if crate::av_link::has_links(project) { return 5; }
    if crate::sequence::has_sources(project) || project.surround_mix.is_some() || crate::scene3d::aux::project_has_aux_features(project) { return 4; }
    if crate::scene3d::project_has_holdouts(project)
        || project.uses_analytic_speed_clock()
        || crate::ext::camera_tracker::project_uses_calibrated_lens(project)
        || crate::color::pipeline::project_uses_hlg_reference_input(project)
    { 3 } else { BASE_SCHEMA_VERSION }
}

/// Check an actual saved project or persisted history against its declared
/// minimum reader schema. Hand-editing away a required header is rejected.
pub(crate) fn validate_project_schema(project: &crate::model::Project, declared: u32) -> Result<(), String> {
    crate::sequence::revisions::validate_persisted(project)?;
    crate::media_pins::validate(project)?;
    crate::ext::verified_dpx::validate_project(project)?;
    crate::ext::verified_dng::validate_project(project)?;
    crate::ext::verified_op1a_source::validate_project(project)?;
    crate::ext::verified_op1a_source::validate_picture_dissolves(project)?;
    crate::ext::aaf_tools::verified_external_edit::validate_project(project)?;
    crate::proxy::verified::validate_project(project)?;
    crate::render::original_vfr::validate_project(project)?;
    crate::sequence::pins::validate(project)?;
    crate::sequence::validate_snapshot(project)?;
    crate::av_link::validate(project)?;
    crate::audio::crossfade::validate_project(project)?;
    crate::audio::native_pcm::validate_project(project)?;
    crate::audio::tempo::validate_project(project)?;
    if let Some(g)=&project.surround_mix{g.validate(&project.tracks)?;g.validate_assets(&project.assets)?;g.validate_spectral_project(project)?;}
    crate::scene3d::validate_holdout_project(project)?;
    crate::ext::st_map::validate_project(project)?;
    crate::ext::flat_exr_aux::validate_project(project)?;
    crate::tracked_temporal_denoise::validate_project(project)?;
    crate::vfx_graph::validate_closed_form_matte_project(project)?;
    crate::vfx_graph::validate_projective_roto_project(project)?;
    crate::vfx_graph::validate_poisson_patch_project(project)?;
    crate::vfx_graph::validate_multi_backing_project(project)?;
    project.validate_analytic_speed_clocks()?;
    crate::reverse_picture::validate_project(project)?;
    crate::color::pipeline::validate_hlg_reference_input_project(project)?;
    crate::color::view_video::validate_pinned_ocio_project(project)?;
    crate::ext::camera_tracker::validate_calibrated_lens_project(project)?;
    if project_schema_version(project) > BASE_SCHEMA_VERSION && declared < project_schema_version(project) {
        return Err(format!("project contains features requiring schema_version {}, but declares {declared}", project_schema_version(project)));
    }
    Ok(())
}

fn tool_version(bin: &str) -> Value {
    match std::process::Command::new(bin).arg("-version").output() {
        Ok(o) if o.status.success() => { let t = String::from_utf8_lossy(&o.stdout); let first = t.lines().next().unwrap_or("").to_string(); json!({"available": true, "version": first.split_whitespace().nth(2).unwrap_or("").to_string(), "banner": first}) }
        Ok(_) => json!({"available": false, "error": "exited with an error"}),
        Err(e) => json!({"available": false, "error": e.to_string()}),
    }
}

/// Short identity stamped into project files and export reports.
pub fn identity() -> Value { json!({"version": VERSION, "commit": COMMIT, "schema_version": SCHEMA_VERSION}) }

/// Full report for kimo_info: identity plus enabled features and backend versions.
pub fn info() -> Value {
    static BACKENDS: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let backends = BACKENDS.get_or_init(|| json!({"ffmpeg": tool_version("ffmpeg"), "ffprobe": tool_version("ffprobe")})).clone();
    json!({"name": "kimo", "version": VERSION, "codename": CODENAME, "commit": COMMIT, "schema_version": SCHEMA_VERSION,
        "features": {"native_ocio": cfg!(feature = "native-ocio")}, "backends": backends,
        "tools": crate::commands::registry_ref().len(), "extension_modules": crate::ext::MODULES.len(),
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" }})
}

/// Add the identity to an object result (export reports); non-objects pass through unchanged.
pub fn stamp(mut v: Value) -> Value { if let Some(o) = v.as_object_mut() { o.insert("kimo".into(), identity()); } v }

/// The "kimo" block written into saved projects: schema_version, created_with (kept from the loaded file) and last_saved_with. None when KIMO_NO_IDENTITY=1
/// (byte-for-byte compatible with files written before build identity existed)
/// unless a compatibility-critical feature requires a reader version guard.
pub fn saved_block(created_with: &mut Option<Value>) -> Option<Value> {
    saved_block_version(created_with, BASE_SCHEMA_VERSION)
}

pub(crate) fn saved_block_version(created_with: &mut Option<Value>, schema_version: u32) -> Option<Value> {
    if schema_version <= BASE_SCHEMA_VERSION && std::env::var("KIMO_NO_IDENTITY").map_or(false, |v| v == "1") { return None; }
    let me = json!({"version": VERSION, "commit": COMMIT});
    let created = created_with.get_or_insert_with(|| me.clone()).clone();
    Some(json!({"schema_version": schema_version, "created_with": created, "last_saved_with": me}))
}
