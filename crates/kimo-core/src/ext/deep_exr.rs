use super::kit::*;
use crate::color::deep::{self, Op};
pub fn commands() -> Vec<Command> {
    let color_route = || json!({"type":"object","description":"Explicit associated deep color pass channel names; base Z/ZBack always used. When provided, unselected AOVs are ignored.","properties":{"r":{"type":"string"},"g":{"type":"string"},"b":{"type":"string"},"a":{"type":"string"}},"required":["r","g","b","a"],"additionalProperties":false});
    let compression = || json!({"type":"string","enum":["none","zips"],"description":"Lossless native deep EXR output compression, default none; ZIPS separately compresses counts and samples with raw fallback"});
    let one = || {
        vec![
            (
                "source_path",
                s("Input deep scanline or one-level deep tiled EXR"),
            ),
            (
                "source_part_index",
                json!({"type":"integer","minimum":0,"description":"File-order part index; required for multipart"}),
            ),
            ("source_channels", color_route()),
            ("path", s("Destination EXR, distinct from sources")),
        ]
    };
    let mut two = one();
    two.push(("other_path", s("Second registered scene-linear deep EXR")));
    two.push(("other_part_index",json!({"type":"integer","minimum":0,"description":"File-order part index; required for multipart"})));
    two.push(("tile_size",json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024},"description":"Optional deep tiled output [width,height]; default scanlines"})));
    two.push(("other_channels", color_route()));
    two.push(("compression", compression()));
    let mut mask = one();
    mask.push((
        "holdout_path",
        s("Registered deep EXR providing only occluder opacity and depths"),
    ));
    mask.push(("holdout_part_index",json!({"type":"integer","minimum":0,"description":"File-order part index; required for multipart"})));
    mask.push(("holdout_channels",json!({"type":"object","description":"Explicit matte opacity channel name; ignores other colors/utility channels; base Z/ZBack preserved.","properties":{"a":{"type":"string"}},"required":["a"],"additionalProperties":false})));
    let input_schema = |matte: bool| {
        json!({"type":"object","properties":{
        "source_path":{"type":"string","description":"Input deep EXR"},
        "part_index":{"type":"integer","minimum":0,"description":"Required for multipart"},
        "channels":if matte{json!({"type":"object","properties":{"a":{"type":"string"}},"required":["a"],"additionalProperties":false})}else{color_route()}
    },"required":["source_path"],"additionalProperties":false})
    };
    let plates = |min: usize| json!({"type":"array","minItems":min,"maxItems":16,"items":input_schema(false)});
    let stack_merge = obj(
        vec![
            ("plates", plates(2)),
            ("path", s("Single tidy deep output EXR")),
            ("compression", compression()),
            (
                "tile_size",
                json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024}}),
            ),
        ],
        &["plates", "path"],
    );
    let stack_flat = obj(
        vec![
            ("plates", plates(1)),
            (
                "holdouts",
                json!({"type":"array","maxItems":15,"items":input_schema(true)}),
            ),
            ("path", s("Single associated flat RGBA output EXR")),
        ],
        &["plates", "path"],
    );
    let mut subset = one();
    subset.retain(|(key, _)| *key != "source_channels");
    subset.push(("source_channels",json!({"type":"object","description":"Explicit associated r/g/b/a route for beauty, a-only route for holdout","properties":{"r":{"type":"string"},"g":{"type":"string"},"b":{"type":"string"},"a":{"type":"string"}},"required":["a"],"additionalProperties":false})));
    subset.push(("role",json!({"type":"string","enum":["beauty","holdout"],"description":"Beauty RGBA or pure A/Z/ZBack matte; default beauty"})));
    subset.push(("data_window",json!({"type":"array","description":"Inclusive absolute EXR [xmin,ymin,xmax,ymax], outside source transparent; default exact input window","minItems":4,"maxItems":4,"items":{"type":"integer","minimum":-2147483648i64,"maximum":2147483647i64}})));
    subset.push(("depth_range",json!({"type":"array","description":"Optional half-open physical depth slab [near,far); intersect homogeneous volumes and preserve optical density","minItems":2,"maxItems":2,"items":{"type":"number","minimum":0}})));
    subset.push(("compression", compression()));
    subset.push(("tile_size",json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024}})));
    let mut conversion = one();
    let space = || json!({"type":"string","enum":["lin_rec709_scene","lin_rec2020_scene","lin_p3d65_scene","lin_ap1_scene","lin_ap0_scene"],"description":"Declared scene-linear ASWF Color Interop ID"});
    conversion.push(("from_space", space()));
    conversion.push(("to_space", space()));
    conversion.push(("exposure_stops",json!({"type":"number","minimum":-20,"maximum":20,"description":"Optional scene-linear radiance scaling, default zero stops"})));
    conversion.push(("matrix",json!({"type":"array","description":"Optional creative 3x3 linear RGB matrix in destination primaries, applied after gamut conversion; no offset/curve","minItems":3,"maxItems":3,"items":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":-16,"maximum":16}}})));
    conversion.push(("compression", compression()));
    conversion.push(("tile_size",json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024}})));
    let mut raw = one();
    raw.retain(|(key, _)| *key != "source_channels");
    raw.push(("channels",json!({"type":"array","description":"Exact case-sensitive source channel names; default all native channels in file order, no renaming or numeric conversion","minItems":1,"maxItems":256,"uniqueItems":true,"items":{"type":"string"}})));
    raw.push(("data_window",json!({"type":"array","description":"Optional inclusive absolute registered EXR crop/pad [xmin,ymin,xmax,ymax]","minItems":4,"maxItems":4,"items":{"type":"integer","minimum":-2147483648i64,"maximum":2147483647i64}})));
    raw.push(("preserve_color_metadata",json!({"type":"boolean","description":"Retain original part-wide color tags; defaults true for all-channel copy, false for channel subset"})));
    raw.push(("metadata_keys",json!({"type":"array","description":"Explicit custom nonstructural header attributes to copy as opaque original bytes; excludes standard idManifest","maxItems":64,"uniqueItems":true,"items":{"type":"string"}})));
    raw.push(("id_manifest_policy",json!({"type":"string","enum":["drop","preserve","prune"],"description":"Default drop. Preserve requires all validated ID channel groups; prune removes only fully omitted groups, refuses half-pairs, retains original dictionary (not a privacy scrub). Both require a valid embedded standard manifest."})));
    raw.push(("compression", compression()));
    raw.push(("tile_size",json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024}})));
    let join = obj(
        vec![
            (
                "inputs",
                json!({"type":"array","minItems":2,"maxItems":8,"description":"Registered deep plates; first input determines output sample order","items":{"type":"object","properties":{"source_path":{"type":"string"},"part_index":{"type":"integer","minimum":0}},"required":["source_path"],"additionalProperties":false}}),
            ),
            (
                "anchors",
                json!({"type":"array","description":"Same named native channels in each input, forming an exact unique sample key per pixel","minItems":1,"maxItems":8,"uniqueItems":true,"items":{"type":"string"}}),
            ),
            ("path", s("Destination combined native-channel deep EXR")),
            ("compression", compression()),
            (
                "allow_reorder",
                json!({"type":"boolean","description":"Explicitly permit unique exact keyed reordering of nonprimary sample lists; default false"}),
            ),
            (
                "metadata_keys",
                json!({"type":"array","maxItems":64,"uniqueItems":true,"description":"Custom metadata keys that must match byte-for-byte in all inputs","items":{"type":"string"}}),
            ),
            (
                "tile_size",
                json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024}}),
            ),
        ],
        &["inputs", "anchors", "path"],
    );
    let density = obj(
        vec![
            (
                "source_path",
                s("Input deep EXR with physical base Z/ZBack"),
            ),
            ("source_part_index", json!({"type":"integer","minimum":0})),
            ("path", s("Output native channel deep EXR")),
            ("compression", compression()),
            (
                "opacity_channel",
                s("Exact selected scalar effective opacity channel"),
            ),
            (
                "color_passes",
                json!({"type":"array","maxItems":8,"description":"Every declared associated scene-linear RGB triple sharing selected opacity; required for beauty","items":{"type":"object","properties":{"r":{"type":"string"},"g":{"type":"string"},"b":{"type":"string"}},"required":["r","g","b"],"additionalProperties":false}}),
            ),
            (
                "role",
                json!({"type":"string","enum":["beauty","holdout"],"description":"Beauty requires associated RGB passes; holdout remaps opacity alone"}),
            ),
            (
                "scope",
                json!({"type":"string","enum":["volumes_only","all_samples"],"description":"Default volumes_only; all_samples explicitly remaps effective point opacity too"}),
            ),
            (
                "density_scale",
                json!({"type":"number","minimum":0,"maximum":64,"description":"Optical density multiplier; zero removes selected extinction and radiance without deleting native sample IDs"}),
            ),
            (
                "metadata_keys",
                json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string"}}),
            ),
            (
                "tile_size",
                json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024}}),
            ),
        ],
        &["source_path", "path", "opacity_channel", "density_scale"],
    );
    let visibility = obj(vec![
        ("source_path",s("Input deep EXR with explicit opacity and physical base Z/ZBack")),
        ("source_part_index",json!({"type":"integer","minimum":0})),
        ("path",s("Destination native deep EXR, distinct from all inputs")),
        ("compression",compression()),
        ("opacity_channel",s("Original scalar effective opacity channel shared by associated passes")),
        ("holdout",json!({"type":"object","description":"Optional registered extinction-only deep plate; nonoverlapping data pixels are transparent","properties":{"source_path":{"type":"string"},"part_index":{"type":"integer","minimum":0},"opacity_channel":{"type":"string"}},"required":["source_path","opacity_channel"],"additionalProperties":false})),
        ("visibility_channel",s("New FLOAT utility coefficient for original associated radiance; not an opacity replacement")),
        ("visible_alpha_channel",s("Optional new FLOAT original-sample visible alpha contribution; sum across a pixel, do not composite again")),
        ("metadata_keys",json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string"}})),
        ("tile_size",json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024}})),
    ], &["source_path","path","opacity_channel","visibility_channel"]);
    let resolve_ids = obj(
        vec![
            (
                "source_path",
                s("Deep EXR containing the standard embedded idManifest metadata attribute"),
            ),
            ("source_part_index", json!({"type":"integer","minimum":0})),
            (
                "id_channel",
                s("Native UINT identity channel or low word of the id2 group"),
            ),
            (
                "id_high_channel",
                s("Second native UINT channel for an id2 group; omit for single-channel id"),
            ),
            (
                "match_components",
                json!({"type":"object","maxProperties":16,"additionalProperties":{"type":"string","maxLength":4096},"description":"Exact component-name to text filters, combined with AND; omit to list"}),
            ),
            (
                "ids",
                json!({"type":"array","minItems":1,"maxItems":1024,"uniqueItems":true,"items":{"type":"string"},"description":"Optional exact hex IDs of the declared width, intersected with component filters"}),
            ),
            (
                "after_id",
                s("Exclusive numeric page cursor, exact 0x-prefixed hexadecimal ID"),
            ),
            (
                "limit",
                json!({"type":"integer","minimum":1,"maximum":128,"description":"Max rows per page; default 64. Use returned next_after_id for another page"}),
            ),
        ],
        &["source_path", "id_channel"],
    );
    let id_mattes = obj(vec![
        ("source_path",s("Original deep EXR with native identity, opacity and physical base depths")),
        ("source_part_index",json!({"type":"integer","minimum":0})),
        ("path",s("Destination registered flat named FLOAT scalar matte EXR")),
        ("opacity_channel",s("Exact effective opacity shared by original samples")),
        ("id_channel",s("Exact native object/instance ID channel; must not be opacity or physical depth")),
        ("id_high_channel",s("High-word native UINT channel, required only for uint64_pair; id_channel names the low word")),
        ("id_domain",json!({"type":"string","enum":["uint32","float32_bits","uint64_pair"],"description":"Explicit native UINT, opaque FLOAT bits, or paired UINTs; use 8 hex digits for single words and 16 for pairs"})),
        ("groups",json!({"type":"array","minItems":1,"maxItems":32,"description":"Each output scalar FLOAT coverage AOV sums original visible-alpha contributions for the exact declared IDs. Groups can overlap.","items":{"type":"object","properties":{"channel":{"type":"string","minLength":1,"maxLength":255},"ids":{"type":"array","minItems":1,"maxItems":256,"uniqueItems":true,"items":{"type":"string","pattern":"^0x([0-9a-fA-F]{8}|[0-9a-fA-F]{16})$"}}},"required":["channel","ids"],"additionalProperties":false}})),
        ("holdout",json!({"type":"object","description":"Optional registered extinction-only deep plate, all selected matte values validated","properties":{"source_path":{"type":"string"},"part_index":{"type":"integer","minimum":0},"opacity_channel":{"type":"string"}},"required":["source_path","opacity_channel"],"additionalProperties":false})),
        ("metadata_keys",json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string"}})),
    ], &["source_path","path","opacity_channel","id_channel","id_domain","groups"]);
    let named_input = |matte: bool| json!({"type":"object","properties":{"label":{"type":"string","minLength":1,"maxLength":253},"source_path":{"type":"string"},"part_index":{"type":"integer","minimum":0},"channels":if matte{json!({"type":"object","properties":{"a":{"type":"string"}},"required":["a"],"additionalProperties":false})}else{color_route()}},"required":["label","source_path"],"additionalProperties":false});
    let contributions = obj(
        vec![
            (
                "plates",
                json!({"type":"array","minItems":1,"maxItems":16,"items":named_input(false),"description":"Original associated scene-linear deep beauty plates with distinct output labels"}),
            ),
            (
                "holdouts",
                json!({"type":"array","maxItems":15,"items":named_input(true),"description":"Optional registered deep extinction-only plates; combined inputs at most 16"}),
            ),
            ("path", s("Destination registered named flat FLOAT EXR")),
            (
                "include_total",
                json!({"type":"boolean","description":"Also write ordinary total beauty RGBA channels, default true"}),
            ),
            (
                "transmittance_channel",
                s("Remaining ray optical transmittance data channel name; default ray.T"),
            ),
        ],
        &["plates", "path"],
    );
    let id_edit = obj(vec![
        ("source_path",s("Original deep EXR with explicitly assigned categorical native IDs, effective opacity and physical base depths")),
        ("source_part_index",json!({"type":"integer","minimum":0})),
        ("path",s("Distinct destination native deep EXR; input is not modified")),
        ("compression",compression()),
        ("id_channel",s("Exact native object/instance ID channel, not selected opacity/radiance or physical depth")),
        ("id_high_channel",s("High-word native UINT channel, required only for uint64_pair; id_channel names the low word")),
        ("id_domain",json!({"type":"string","enum":["uint32","float32_bits","uint64_pair"]})),
        ("ids",json!({"type":"array","minItems":1,"maxItems":4096,"uniqueItems":true,"description":"Exact hexadecimal labels: 16 digits for uint64_pair, 8 otherwise","items":{"type":"string","pattern":"^0x([0-9a-fA-F]{8}|[0-9a-fA-F]{16})$"}})),
        ("mode",json!({"type":"string","enum":["keep","remove"],"description":"Keep matching and mute others, or remove matching optical contributions. Every original sample/identity remains."})),
        ("opacity_channel",s("Exact scalar effective opacity to mute")),
        ("role",json!({"type":"string","enum":["beauty","holdout"],"description":"Beauty requires explicitly declared associated RGB passes; alpha-only holdout must have no corresponding RGB pass"})),
        ("color_passes",json!({"type":"array","maxItems":8,"description":"All declared associated scene-linear RGB triples sharing the selected opacity (required for beauty)","items":{"type":"object","properties":{"r":{"type":"string"},"g":{"type":"string"},"b":{"type":"string"}},"required":["r","g","b"],"additionalProperties":false}})),
        ("independent_color_channels",json!({"type":"array","maxItems":256,"uniqueItems":true,"description":"Explicit conventional RGB-looking channels known independent of the selected opacity; required for ambiguous unedited RGB passes without a distinct matching alpha","items":{"type":"string"}})),
        ("metadata_keys",json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string"}})),
        ("tile_size",json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024}})),
    ], &["source_path","path","id_channel","id_domain","ids","mode","opacity_channel"]);
    let light_group_rgb = || json!({"type":"object","properties":{"r":{"type":"string"},"g":{"type":"string"},"b":{"type":"string"}},"required":["r","g","b"],"additionalProperties":false});
    let light_groups = obj(
        vec![
            (
                "source_path",
                s("Absolute reviewed native scalar-associated deep EXR original"),
            ),
            (
                "sha256",
                json!({"type":"string","pattern":"^[0-9a-f]{64}$"}),
            ),
            (
                "source_part_index",
                json!({"type":"integer","minimum":0,"description":"Explicit selected deep part, required for multipart"}),
            ),
            ("path", s("New absolute deep EXR, no clobber")),
            (
                "association",
                json!({"type":"string","enum":["scalar_associated_scene_linear"]}),
            ),
            (
                "additive_group_contract",
                json!({"type":"string","enum":["reviewed_disjoint_additive_contributions_in_beauty"],"description":"Caller confirms every explicitly routed group is a disjoint additive light contribution already included once in the beauty and shares its original scalar A"}),
            ),
            ("opacity_channel", json!({"type":"string","enum":["A"]})),
            ("beauty", light_group_rgb()),
            (
                "groups",
                json!({"type":"array","minItems":1,"maxItems":8,"items":{"type":"object","properties":{"channels":light_group_rgb(),"gain":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":64}}},"required":["channels","gain"],"additionalProperties":false}}),
            ),
            (
                "metadata_keys",
                json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string","pattern":"^studio\\."},"description":"Explicit reviewed opaque studio.* custom metadata; standard IDManifest automatically validated and preserved"}),
            ),
            (
                "tile_size",
                json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024}}),
            ),
            ("compression", compression()),
        ],
        &[
            "source_path",
            "sha256",
            "path",
            "association",
            "additive_group_contract",
            "opacity_channel",
            "beauty",
            "groups",
        ],
    );
    let object_sequence = obj(
        vec![
            (
                "output_dir",
                s("New absolute verified associated transparent EXR sequence package"),
            ),
            (
                "width",
                json!({"type":"integer","minimum":1,"maximum":4096}),
            ),
            (
                "height",
                json!({"type":"integer","minimum":1,"maximum":4096}),
            ),
            ("first_frame", json!({"type":"integer","minimum":0})),
            (
                "rate",
                json!({"type":"object","properties":{"num":{"type":"integer","minimum":1},"den":{"type":"integer","minimum":1}},"required":["num","den"],"additionalProperties":false}),
            ),
            ("gamut", json!({"type":"integer","minimum":0,"maximum":4})),
            (
                "reference_white_nits",
                json!({"type":"number","minimum":1,"maximum":10000}),
            ),
            (
                "association",
                json!({"type":"string","enum":["scalar_associated_scene_linear"]}),
            ),
            (
                "overlap_model",
                json!({"type":"string","enum":["homogeneous_optical_depth"]}),
            ),
            (
                "coincident_points",
                json!({"type":"string","enum":["simultaneous_optical_samples"]}),
            ),
            (
                "source_part_index",
                json!({"type":"integer","minimum":0,"maximum":63}),
            ),
            ("id_channel", s("Exact original UINT ID or id2 low word")),
            (
                "id_high_channel",
                s("Exact original native UINT id2 high word; omit for UINT32"),
            ),
            (
                "selection",
                json!({"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","minProperties":1,"maxProperties":16,"additionalProperties":{"type":"string","maxLength":4096}},"description":"Unique complete exact component-name/value tuples from one standard shot/stable IDManifest group"}),
            ),
            (
                "frames",
                json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","properties":{"frame":{"type":"integer","minimum":0},"source_path":{"type":"string"},"bytes":{"type":"integer","minimum":8},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["frame","source_path","bytes","sha256"],"additionalProperties":false}}),
            ),
        ],
        &[
            "output_dir",
            "width",
            "height",
            "first_frame",
            "rate",
            "gamut",
            "reference_white_nits",
            "association",
            "overlap_model",
            "coincident_points",
            "id_channel",
            "selection",
            "frames",
        ],
    );
    let mut chromatic_object_grade = object_sequence.clone();
    chromatic_object_grade["properties"]["output_dir"] =
        s("New absolute verified opaque scene-linear FLOAT sequence package");
    chromatic_object_grade["properties"]["association"]["enum"] =
        json!(["component_associated_scene_linear"]);
    chromatic_object_grade["properties"]["gain_rgb"] = json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":64},"description":"Per-component linear gains (binary32) on selected original radiance only"});
    chromatic_object_grade["required"]
        .as_array_mut()
        .unwrap()
        .push(json!("gain_rgb"));
    chromatic_object_grade["properties"]["frames"]["items"]["properties"]["opaque_background"] = json!({"type":"object","properties":{"path":{"type":"string"},"bytes":{"type":"integer","minimum":8},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["path","bytes","sha256"],"additionalProperties":false});
    let mut deep_delivery = chromatic_object_grade.clone();
    deep_delivery["properties"]["output_dir"] = s("New absolute native deep EXR sequence delivery directory");
    deep_delivery["properties"]["frames"] = object_sequence["properties"]["frames"].clone();
    deep_delivery["properties"]["tile_size"] = json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024},"description":"Optional single-level native deep tile extent; absent writes deep scanlines"});
    deep_delivery["properties"]["compression"] = json!({"type":"string","enum":["none","zips"],"default":"zips"});
    let mut deep_density_delivery = deep_delivery.clone();
    deep_density_delivery["properties"].as_object_mut().unwrap().remove("gain_rgb");
    deep_density_delivery["properties"]["density_scale"] = json!({"type":"number","minimum":0,"maximum":64,"description":"Common binary32 homogeneous optical and emission-density multiplier; finite positive extinction must remain representable"});
    deep_density_delivery["properties"]["density_contract"] = json!({"type":"string","enum":["scale_homogeneous_interval_extinction_and_emission_density"]});
    let required=deep_density_delivery["required"].as_array_mut().unwrap();
    required.retain(|v|v!="gain_rgb");
    required.extend([json!("density_scale"),json!("density_contract")]);
    let mut chromatic_recorded_light_shot=deep_delivery.clone();
    chromatic_recorded_light_shot["properties"].as_object_mut().unwrap().remove("gain_rgb");
    chromatic_recorded_light_shot["properties"]["additive_group_contract"]=json!({"type":"string","enum":["reviewed_disjoint_component_associated_contributions_in_beauty"]});
    chromatic_recorded_light_shot["properties"]["groups"]=json!({"type":"array","minItems":1,"maxItems":8,"items":{"type":"object","properties":{"name":{"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,31}$"},"gain_rgb":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":64}}},"required":["name","gain_rgb"],"additionalProperties":false},"description":"Declare every native stored additive group as NAME.R/G/B; use unity to retain a group. All groups inherit the original component opacities."});
    let required=chromatic_recorded_light_shot["required"].as_array_mut().unwrap();
    required.retain(|v|v!="gain_rgb"); required.extend([json!("groups"),json!("additive_group_contract")]);
    let mut light_space_shadow=object_sequence.clone();
    let props=light_space_shadow["properties"].as_object_mut().unwrap();props.remove("gain_rgb");
    props.insert("association".into(),json!({"type":"string","enum":["component_associated_scene_linear"]}));
    props.insert("shadow_width".into(),json!({"type":"integer","minimum":1,"maximum":4096}));
    props.insert("shadow_height".into(),json!({"type":"integer","minimum":1,"maximum":4096}));
    props.insert("light_projection_id".into(),json!({"type":"string","pattern":"^[0-9a-f]{64}$","description":"Reviewed calibrated shared external orthographic directional light-space projection identity"}));
    props.insert("light_depth_units".into(),json!({"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,31}$"}));
    props.insert("light_ray_model".into(),json!({"type":"string","enum":["orthographic_directional_texel_center_dyadic_65536_v1"]}));
    props.insert("direct_light_group".into(),json!({"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,31}$"}));
    props.insert("recorded_light_groups".into(),json!({"type":"array","minItems":1,"maxItems":8,"uniqueItems":true,"items":{"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,31}$"}}));
    props.insert("direct_light_contract".into(),json!({"type":"string","enum":["reviewed_unshadowed_selected_direct_light_group_in_beauty"]}));
    props.insert("receiver_part_name".into(),json!({"type":"string","minLength":1,"maxLength":255}));
    props.insert("compression".into(),compression());
    props.insert("output_dir".into(),s("New reviewed native camera deep receiver delivery; no overwrite"));
    let frame=&mut props.get_mut("frames").unwrap()["items"];
    frame["properties"].as_object_mut().unwrap().remove("opaque_background");
    frame["properties"]["shadow_map"]=json!({"type":"object","additionalProperties":false,"properties":{"source_path":{"type":"string"},"bytes":{"type":"integer","minimum":8},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"source_part_index":{"type":"integer","minimum":0,"maximum":63},"source_part_name":{"type":"string","minLength":1,"maxLength":255}},"required":["source_path","bytes","sha256"]});
    frame["required"].as_array_mut().unwrap().push(json!("shadow_map"));
    let required=light_space_shadow["required"].as_array_mut().unwrap();required.retain(|x|x!="gain_rgb");
    required.extend(["shadow_width","shadow_height","light_projection_id","light_depth_units","light_ray_model","direct_light_group","recorded_light_groups","direct_light_contract"].map(|x|json!(x)));
    let mut asset_patch=object_sequence.clone();
    let props=asset_patch["properties"].as_object_mut().unwrap();
    props.insert("association".into(),json!({"type":"string","enum":["component_associated_scene_linear"]}));
    props.insert("output_dir".into(),s("New sealed native selective render-version replacement delivery; never overwrite"));
    props.insert("camera_depth_units".into(),json!({"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,31}$"}));
    props.insert("replacement_contract".into(),json!({"type":"string","enum":["reviewed_unculled_independent_native_camera_samples"]}));
    props.insert("native_aov_channels".into(),json!({"type":"array","maxItems":16,"uniqueItems":true,"items":{"type":"string","pattern":"^[A-Za-z0-9_.-]{1,128}$"},"description":"All additional native words explicitly admitted as opaque original AOVs; may be empty. No inferred AOV meaning."}));
    props.insert("base_part_name".into(),json!({"type":"string","minLength":1,"maxLength":255}));
    props.insert("compression".into(),compression());
    let f=&mut props.get_mut("frames").unwrap()["items"];
    f["properties"]["camera_projection_id"]=json!({"type":"string","pattern":"^[0-9a-f]{64}$","description":"Actual matching calibrated camera-ray projection SHA256 of both original sources at this frame"});
    f["properties"]["replacement"]=json!({"type":"object","additionalProperties":false,"properties":{"source_path":{"type":"string"},"bytes":{"type":"integer","minimum":8},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"source_part_index":{"type":"integer","minimum":0,"maximum":63},"source_part_name":{"type":"string","minLength":1,"maxLength":255}},"required":["source_path","bytes","sha256"]});
    f["required"].as_array_mut().unwrap().extend([json!("camera_projection_id"),json!("replacement")]);
    asset_patch["required"].as_array_mut().unwrap().extend(["camera_depth_units","replacement_contract","native_aov_channels"].map(|x|json!(x)));
    let mut diffuse_texture=object_sequence.clone();
    let props=diffuse_texture["properties"].as_object_mut().unwrap();
    props.insert("association".into(),json!({"type":"string","enum":["component_associated_scene_linear"]}));
    props.insert("output_dir".into(),s("New native selected diffuse material retexture shot; no overwrite"));
    props.insert("uv_chart_id".into(),json!({"type":"string","pattern":"^[0-9a-f]{64}$"}));
    props.insert("uv_coordinate_model".into(),json!({"type":"string","enum":["explicit_texel_center_dyadic_65536_v1"]}));
    props.insert("diffuse_contract".into(),json!({"type":"string","enum":["reviewed_diagonal_independent_component_diffuse_in_beauty"]}));
    props.insert("native_aov_channels".into(),json!({"type":"array","maxItems":16,"uniqueItems":true,"items":{"type":"string","pattern":"^[A-Za-z0-9_.-]{1,128}$"},"description":"All other original native opaque AOVs (optional values but explicit list, even when empty); unchanged."}));
    props.insert("receiver_part_name".into(),json!({"type":"string","minLength":1,"maxLength":255}));
    props.insert("compression".into(),compression());
    props.insert("texture".into(),json!({"type":"object","additionalProperties":false,"properties":{"source_path":{"type":"string"},"bytes":{"type":"integer","minimum":8},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"width":{"type":"integer","minimum":1,"maximum":4096},"height":{"type":"integer","minimum":1,"maximum":4096}},"required":["source_path","bytes","sha256","width","height"],"description":"Single reviewed static scene-linear FLOAT RGB uncompressed reflectance image; exact material chart declaration, no alpha or time/view transform."}));
    diffuse_texture["required"].as_array_mut().unwrap().extend(["uv_chart_id","uv_coordinate_model","diffuse_contract","native_aov_channels","texture"].map(|x|json!(x)));
    let mut chromatic_depth_partition=deep_delivery.clone();
    let p=chromatic_depth_partition["properties"].as_object_mut().unwrap();
    for n in ["gain_rgb","selection","tile_size"] {p.remove(n);}
    p.insert("cuts".into(),json!({"type":"array","minItems":1,"maxItems":7,"items":{"type":"number","exclusiveMinimum":0},"description":"Finite strictly increasing physical depth cuts after canonical binary32 conversion; resulting 2..8 half-open exhaustive native bands"}));
    p.insert("recorded_light_groups".into(),json!({"type":"array","maxItems":8,"uniqueItems":true,"items":{"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,31}$"},"description":"Every optional original complete native FLOAT NAME.R/G/B recorded group, sharing the base component opacities"}));
    p.insert("additive_group_contract".into(),json!({"type":"string","enum":["reviewed_disjoint_component_associated_contributions_in_beauty"]}));
    let required=chromatic_depth_partition["required"].as_array_mut().unwrap();
    required.retain(|v|v!="gain_rgb" && v!="selection");required.push(json!("cuts"));
    let mut chromatic_contribution_shot = object_sequence.clone();
    let props=chromatic_contribution_shot["properties"].as_object_mut().unwrap();
    for key in ["id_channel","id_high_channel","selection","source_part_index"]{props.remove(key);}
    props.insert("association".into(),json!({"type":"string","enum":["component_associated_scene_linear"]}));
    props.insert("output_dir".into(),s("New verified multi-plate native FLOAT contribution AOV sequence package"));
    props.insert("plates".into(),json!({"type":"array","minItems":2,"maxItems":8,"items":{"type":"object","properties":{"name":{"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,31}$"},"role":{"type":"string","enum":["beauty","holdout"]},"id_channel":{"type":"string"},"id_high_channel":{"type":"string"}},"required":["name","role"],"additionalProperties":false}}));
    props.insert("frames".into(),json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","properties":{"frame":{"type":"integer","minimum":0},"sources":{"type":"array","minItems":2,"maxItems":8,"items":{"type":"object","properties":{"plate":{"type":"string"},"source_path":{"type":"string"},"bytes":{"type":"integer","minimum":8},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"source_part_index":{"type":"integer","minimum":0,"maximum":63}},"required":["plate","source_path","bytes","sha256"],"additionalProperties":false}},"opaque_background":{"type":"object","properties":{"path":{"type":"string"},"bytes":{"type":"integer","minimum":8},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["path","bytes","sha256"],"additionalProperties":false}},"required":["frame","sources"],"additionalProperties":false}}));
    let required=chromatic_contribution_shot["required"].as_array_mut().unwrap();
    required.retain(|v|v!="id_channel" && v!="selection");required.push(json!("plates"));
    chromatic_contribution_shot["properties"]["frames"]["items"]["properties"]["sources"]["items"]["properties"]["source_part_name"]=json!({"type":"string","minLength":1,"maxLength":255,"description":"Exact original standard multipart part name for explicit part index; required when multiple selected parts share a physical source file"});
    let mut chromatic_spatial=chromatic_contribution_shot.clone();
    chromatic_spatial["properties"]["width"]["maximum"]=json!(1024);
    chromatic_spatial["properties"]["height"]["maximum"]=json!(1024);
    chromatic_spatial["properties"]["plates"]["maxItems"]=json!(4);
    chromatic_spatial["properties"]["frames"]["items"]["properties"]["sources"]["maxItems"]=json!(4);
    chromatic_spatial["properties"]["spatial_grid_model"]=json!({"type":"string","enum":["renderer_4x4_equal_texel_center_row_major_v1"]});
    chromatic_spatial["properties"]["coverage_contract"]=json!({"type":"string","enum":["reviewed_unaveraged_constant_optics_on_native_mask_lanes"]});
    chromatic_spatial["properties"]["frames"]["items"]["properties"]["camera_sample_grid_id"]=json!({"type":"string","pattern":"^[0-9a-f]{64}$","description":"Exact calibrated original camera spatial sample grid identity, physically present on all original parts and actual 4x backing at this frame"});
    chromatic_spatial["properties"]["frames"]["items"]["properties"]["opaque_background"]["description"]=json!("Optional actual registered 4xW by 4xH original uncompressed native FLOAT opaque RGB(A) backing at the exact original camera micro-ray grid and clock; one source sample per lane");
    chromatic_spatial["properties"]["frames"]["items"]["required"].as_array_mut().unwrap().push(json!("camera_sample_grid_id"));
    chromatic_spatial["required"].as_array_mut().unwrap().extend([json!("spatial_grid_model"),json!("coverage_contract")]);
    let chromatic_volume=obj(vec![
        ("output_dir",s("New sealed native unculled chromatic deep volume EXR shot directory")),
        ("width",json!({"type":"integer","minimum":1,"maximum":1024})),
        ("height",json!({"type":"integer","minimum":1,"maximum":1024})),
        ("first_frame",json!({"type":"integer","minimum":0})),
        ("rate",chromatic_contribution_shot["properties"]["rate"].clone()),
        ("gamut",json!({"type":"integer","minimum":0,"maximum":4})),
        ("reference_white_nits",json!({"type":"number","minimum":1,"maximum":10000})),
        ("field_model",json!({"type":"string","enum":["reviewed_camera_space_piecewise_constant_extinction_emission_per_metre_v1"]})),
        ("camera_model",json!({"type":"string","enum":["centred_dyadic_pinhole_camera_z_metres_v1"]})),
        ("camera_slope_shift",json!({"type":"integer","minimum":1,"maximum":16,"description":"Exact centered pixel-center camera slopes (2x+1-W, H-2y-1)/2^shift, axial camera Z in metres."})),
        ("grid",json!({"type":"object","additionalProperties":false,"properties":{
            "dimensions":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"integer","minimum":1,"maximum":64}},
            "origin_ticks":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"integer","minimum":-1048576,"maximum":1048576}},
            "cell_ticks":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"integer","minimum":1,"maximum":2097152}},
            "position_shift":{"type":"integer","minimum":0,"maximum":20}
        },"required":["dimensions","origin_ticks","cell_ticks","position_shift"],"description":"Reviewed camera-space x-fast Cartesian field; native positions in exact dyadic metre ticks."})),
        ("frames",json!({"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","additionalProperties":false,"properties":{
            "frame":{"type":"integer","minimum":0},"source_path":{"type":"string"},"bytes":{"type":"integer","minimum":92},
            "sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}
        },"required":["frame","source_path","bytes","sha256"]},"description":"Actual distinct original KDVOL001 physical coefficient fields; each header binds camera/grid config SHA, frame and exact source clock."})),
        ("compression",compression())
    ],&["output_dir","width","height","first_frame","rate","gamut","reference_white_nits","field_model","camera_model","camera_slope_shift","grid","frames"]);
    let mut chromatic_shutter=chromatic_contribution_shot.clone();
    let phase_sources=chromatic_contribution_shot["properties"]["frames"]["items"]["properties"]["sources"].clone();
    let phase_background=chromatic_contribution_shot["properties"]["frames"]["items"]["properties"]["opaque_background"].clone();
    chromatic_shutter["properties"]["plates"]["maxItems"]=json!(4);
    chromatic_shutter["properties"]["source_first_frame"]=json!({"type":"integer","minimum":0,"description":"Exact source high-rate frame ID anchoring bin zero of the first output frame"});
    chromatic_shutter["properties"]["source_rate"]=chromatic_shutter["properties"]["rate"].clone();
    chromatic_shutter["properties"]["source_bins_per_frame"]=json!({"type":"integer","minimum":2,"maximum":8});
    for n in ["shutter_open_bin","shutter_close_bin"]{chromatic_shutter["properties"][n]=json!({"type":"integer","minimum":0,"maximum":8});}
    chromatic_shutter["properties"]["exposure_response_weights"]=json!({"type":"array","minItems":2,"maxItems":8,"items":{"type":"integer","minimum":1,"maximum":65535},"description":"Positive exact integer response weights over the aligned whole open shutter bins"});
    chromatic_shutter["properties"]["phase_model"]=json!({"type":"string","enum":["reviewed_held_source_bin_representatives"]});
    chromatic_shutter["properties"]["named_plate_ledgers"]=json!({"type":"boolean","description":"Optional time-integrated original plate radiance and absorbed fractions, not OVER layers"});
    chromatic_shutter["properties"]["frames"]=json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","additionalProperties":false,"properties":{"frame":{"type":"integer","minimum":0},"phases":{"type":"array","minItems":2,"maxItems":8,"items":{"type":"object","additionalProperties":false,"properties":{"bin":{"type":"integer","minimum":0,"maximum":7},"source_frame":{"type":"integer","minimum":0},"sources":phase_sources,"opaque_background":phase_background},"required":["bin","source_frame","sources"]}}},"required":["frame","phases"]}});
    chromatic_shutter["required"].as_array_mut().unwrap().extend(["source_first_frame","source_rate","source_bins_per_frame","shutter_open_bin","shutter_close_bin","exposure_response_weights","phase_model"].map(|v|json!(v)));
    let mut chromatic_affine_shot=chromatic_contribution_shot.clone();
    chromatic_affine_shot["properties"]["target_gamut"]=json!({"type":"integer","minimum":0,"maximum":4,"description":"Explicit target scene-linear RGB basis"});
    chromatic_affine_shot["properties"]["adaptation"]=json!({"type":"string","enum":["bradford"]});
    chromatic_affine_shot["required"].as_array_mut().unwrap().extend([json!("target_gamut"),json!("adaptation")]);
    let apply_chromatic_affine=obj(vec![
        ("source_package_dir",s("Reviewed sealed affine transport utility package directory")),
        ("manifest_sha256",json!({"type":"string","pattern":"^[0-9a-f]{64}$"})),
        ("provenance_sha256",json!({"type":"string","pattern":"^[0-9a-f]{64}$"})),
        ("output_dir",s("New ordinary opaque target-basis EXR sequence directory")),
        ("frames",json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","properties":{"frame":{"type":"integer","minimum":0},"opaque_background":{"type":"object","properties":{"path":{"type":"string"},"bytes":{"type":"integer","minimum":8},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["path","bytes","sha256"],"additionalProperties":false}},"required":["frame","opaque_background"],"additionalProperties":false}})),
    ], &["source_package_dir","manifest_sha256","provenance_sha256","output_dir","frames"]);
    let mut verified_chromatic_multipart=chromatic_contribution_shot.clone();
    verified_chromatic_multipart["properties"]["plates"]["items"]["required"]=json!(["name","role","id_channel"]);
    verified_chromatic_multipart["properties"]["frames"]["items"]["properties"].as_object_mut().unwrap().remove("opaque_background");
    verified_chromatic_multipart["properties"]["output_dir"]=s("New sealed standard native multipart OpenEXR shot sequence directory");
    let mut chromatic_group_shot=chromatic_contribution_shot.clone();
    chromatic_group_shot["properties"]["plates"]["items"]["required"]=json!(["name","role","id_channel"]);
    chromatic_group_shot["properties"]["groups"]=json!({"type":"array","minItems":1,"maxItems":7,"items":{"type":"object","properties":{"name":{"type":"string","pattern":"^[A-Za-z][A-Za-z0-9_]{0,31}$"},"matches":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","properties":{"plate":{"type":"string"},"components":{"type":"object","minProperties":1,"maxProperties":16,"additionalProperties":{"type":"string","maxLength":4096}}},"required":["plate","components"],"additionalProperties":false}}},"required":["name","matches"],"additionalProperties":false}});
    chromatic_group_shot["required"].as_array_mut().unwrap().push(json!("groups"));
    let chromatic_finish = obj(
        vec![
            (
                "output_dir",
                s("New absolute verified ordinary opaque EXR sequence package directory"),
            ),
            (
                "width",
                json!({"type":"integer","minimum":1,"maximum":8192}),
            ),
            (
                "height",
                json!({"type":"integer","minimum":1,"maximum":8192}),
            ),
            ("first_frame", json!({"type":"integer","minimum":0})),
            (
                "rate",
                json!({"type":"object","properties":{"num":{"type":"integer","minimum":1},"den":{"type":"integer","minimum":1}},"required":["num","den"],"additionalProperties":false}),
            ),
            ("gamut", json!({"type":"integer","minimum":0,"maximum":4})),
            (
                "reference_white_nits",
                json!({"type":"number","minimum":1,"maximum":10000}),
            ),
            (
                "frames",
                json!({"type":"array","minItems":1,"maxItems":512,"items":{"type":"object","properties":{"frame":{"type":"integer","minimum":0},"source_path":{"type":"string"},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"opaque_background":{"type":"object","properties":{"path":{"type":"string"},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["path","sha256"],"additionalProperties":false}},"required":["frame","source_path","sha256"],"additionalProperties":false}}),
            ),
        ],
        &[
            "output_dir",
            "width",
            "height",
            "first_frame",
            "rate",
            "gamut",
            "reference_white_nits",
            "frames",
        ],
    );
    let chromatic_stack = obj(
        vec![
            (
                "plates",
                json!({"type":"array","minItems":2,"maxItems":8,"description":"Distinct single-part reviewed registered component-associated deep EXRs, matching scene-linear basis and native optical/depth declarations","items":{"type":"object","additionalProperties":false,"properties":{"source_path":{"type":"string"},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["source_path","sha256"]}}),
            ),
            (
                "path",
                s("New tagged component-alpha FLOAT EXR; no clobber"),
            ),
            (
                "association",
                json!({"type":"string","enum":["component_associated_scene_linear"]}),
            ),
            (
                "overlap_model",
                json!({"type":"string","enum":["homogeneous_optical_depth"],"description":"Intersecting depth intervals contribute simultaneous homogeneous optical density and associated radiance, independently for R/AR, G/AG, B/AB and general A"}),
            ),
            (
                "coincident_points",
                json!({"type":"string","enum":["simultaneous_optical_samples"],"description":"Coincident point records retain their simultaneous optical multiplicity until the final solve; not ordered OVER"}),
            ),
        ],
        &[
            "plates",
            "path",
            "association",
            "overlap_model",
            "coincident_points",
        ],
    );
    let chromatic_merge = obj(
        vec![
            (
                "plates",
                json!({"type":"array","minItems":2,"maxItems":8,"description":"Distinct single-part reviewed deep EXRs with identical registered metadata and native component-alpha/depth channel declarations","items":{"type":"object","additionalProperties":false,"properties":{"source_path":{"type":"string"},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["source_path","sha256"]}}),
            ),
            ("path", s("New tagged deep EXR; no clobber")),
            (
                "association",
                json!({"type":"string","enum":["component_associated_scene_linear"]}),
            ),
            (
                "coincident_points",
                json!({"type":"string","enum":["preserve_simultaneous_samples"],"description":"Coincident points retain separate native records in stable request/native order, not ordered OVER; reject intersecting volumes or interior points"}),
            ),
            ("compression", compression()),
        ],
        &["plates", "path", "association", "coincident_points"],
    );
    let chromatic_over = obj(
        vec![
            (
                "plates",
                json!({"type":"array","minItems":2,"maxItems":8,"description":"Explicit foreground-to-background order, each exact reviewed tagged native component-alpha FLOAT scanline plate","items":{"type":"object","additionalProperties":false,"properties":{"source_path":{"type":"string"},"sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["source_path","sha256"]}}),
            ),
            (
                "path",
                s("New tagged component-alpha FLOAT EXR destination; no clobber"),
            ),
        ],
        &["plates", "path"],
    );
    let chromatic = obj(vec![
        ("source_path",s("Original deep EXR with explicit component-alpha associated scene-linear optical samples")),
        ("source_part_index",json!({"type":"integer","minimum":0})),
        ("path",s("Destination flat FLOAT A/AR/AG/AB/R/G/B EXR; distinct from source")),
        ("layer",s("Optional exact dotted native layer containing all seven standard channels; omitted selects the base layer. No alpha fallback.")),
        ("association",json!({"type":"string","enum":["component_associated_scene_linear"],"description":"Caller confirms R↔AR, G↔AG, B↔AB associated scene-linear samples, with independent general A"})),
    ], &["source_path","path","association"]);
    let assemble = obj(
        vec![
            (
                "parts",
                json!({"type":"array","minItems":2,"maxItems":16,"description":"Distinct original native deep parts in explicit output order. All original channel/count/payload bits are preserved, no recompression.","items":{"type":"object","properties":{"name":{"type":"string","minLength":1,"maxLength":255},"source_path":{"type":"string"},"part_index":{"type":"integer","minimum":0,"description":"Explicitly required for multipart sources"},"metadata_keys":{"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string"}}},"required":["name","source_path"],"additionalProperties":false}}),
            ),
            (
                "path",
                s("Destination genuine multipart deep EXR, distinct from all inputs"),
            ),
            (
                "inherit_missing_shared_metadata",
                json!({"type":"boolean","description":"Explicitly allow missing shared optional chromaticities/timeCode to inherit the sole matching defined value; conflicting declarations always fail, default strict false"}),
            ),
        ],
        &["parts", "path"],
    );
    vec![
        Command{name:"assemble_deep_parts",description:"Package selected native deep parts into one actual multipart OpenEXR. Preserve original channel declarations and checked packed count/sample bytes without re-encoding or optical merge.",mutates:false,schema:assemble,run:|_,a|deep::assemble_parts(a)},
        Command{name:"resolve_deep_ids",description:"Resolve artist-facing names and exact IDs from standard embedded OpenEXR deep metadata. Read native UINT id or id2 groups without decoding sample pixels, guessing labels or consulting sidecars.",mutates:false,schema:resolve_ids,run:|_,a|deep::resolve_ids(a)},
        Command{name:"mask_deep_ids",description:"Isolate or remove exact native deep sample IDs by setting selected associated radiance and opacity to native zero. Retain every original identity, depth, sample list, and unmuted native bit. Recompute optical occlusion from retained original samples, not an image-space mask.",mutates:false,schema:id_edit,run:|_,a|deep::mask_ids(a)},
        Command{name:"render_deep_stack_contributions",description:"Jointly composite registered deep plates and holdouts in one optical sweep. Emit each plate's visible associated RGB/alpha or holdout absorption as named flat FLOAT AOVs and remaining optical transmittance.",mutates:false,schema:contributions,run:|_,a|deep::stack::contributions(a)},
        Command{name:"render_deep_id_mattes",description:"Render exact object contribution mattes from native deep UINT or FLOAT-bit IDs. Sum visible opacity across overlapping depths and optional holdout into named flat FLOAT data channels, not averaged IDs.",mutates:false,schema:id_mattes,run:|_,a|deep::render_id_mattes(a)},
        Command{name:"annotate_deep_visibility",description:"Annotate original deep samples with optical visibility weights and keep native channels and sample identities. Uses optional deep holdout for associated radiance/AOV or identity matte contribution.",mutates:false,schema:visibility,run:|_,a|deep::annotate_visibility(a)},
        Command{name:"remap_deep_density",description:"Scale homogeneous deep optical density and associated radiance while retaining all original sample identities and unedited native AOV bits.",mutates:false,schema:density,run:|_,a|deep::remap_density(a)},
        Command{name:"join_deep_channels",description:"Reassemble native deep AOV channels by explicitly declared unique per-pixel sample keys; preserve exact bits and primary sample order.",mutates:false,schema:join,run:|_,a|deep::join_raw(a)},
        Command{name:"extract_deep_channels",description:"Losslessly select original native UINT/HALF/FLOAT deep channels and registered pixels, preserving per-sample bits, names and order.",mutates:false,schema:obj(raw,&["source_path","path"]),run:|_,a|deep::extract_raw(a)},
        Command{name:"convert_deep_color",description:"Convert original associated deep RGB between declared scene-linear gamuts with Bradford adaptation; preserve alpha, sample order and depth.",mutates:false,schema:obj(conversion,&["source_path","path","from_space","to_space"]),run:|_,a|deep::transform::run(a)},
        Command{name:"subset_deep_exr",description:"Crop or pad registered deep pixels and optionally restrict physical depth, preserving original sample order and multiplicity.",mutates:false,schema:obj(subset,&["source_path","path"]),run:|_,a|deep::subset::run(a)},
        Command{name:"merge_deep_stack",description:"Merge up to 16 original deep plates in one optical-depth sweep, preserving coincident opaque multiplicity before one tidy EXR write.",mutates:false,schema:stack_merge,run:|_,a|deep::stack::run(true,a)},
        Command{name:"flatten_deep_stack",description:"Composite original deep beauty and optional holdout plates together in depth, without intermediate deep-write rounding, to associated RGBA.",mutates:false,schema:stack_flat,run:|_,a|deep::stack::run(false,a)},
        Command{name:"merge_deep_exr",description:"Combine deep RGBA,Z[,ZBack] EXRs in optical depth, split overlapping volumes and write a tidy float32 deep scanline or one-level tiled EXR. No flat-layer approximation.",mutates:false,schema:obj(two,&["source_path","other_path","path"]),run:|_,a|deep::run(Op::Merge,a)},
        Command{name:"replace_verified_chromatic_deep_diffuse_texture_sequence",description:"Retexture selected native camera-deep point surfaces using recorded chart texel coordinates and independent diagonal diffuse response. Verify original stored diffuse product, preserve signed HDR unrounded response delta, exact identity words and all other native optical/ID/utility records. Static reviewed FLOAT RGB reflectance map; no inferred material/light decomposition, BRDF, GI or geometry.",mutates:false,schema:diffuse_texture,run:|_,a|deep::chromatic_diffuse_texture(a)},
        Command{name:"replace_verified_chromatic_deep_object_sequence",description:"Replace selected original material/object IDs in reviewed unculled camera-native deep layers with a separately rendered selected-only asset. Exact registered native camera projection, complete dictionary and native declarations, preserve every original base survivor and donor word and order, atomic verified native shot. No inferred missing geometry, altered indirect lighting, depth merging, scalar matte or flatten.",mutates:false,schema:asset_patch,run:|_,a|deep::chromatic_asset_patch(a)},
        Command{name:"transfer_verified_chromatic_deep_shadow_sequence",description:"Transfer reviewed light-space deep shadows onto selected camera-deep point surfaces. Edit recorded unshadowed direct-light group and original beauty using external orthographic absorption maps and exact native receiver texel coordinates. Evaluate point-before/partial volume optical transmission per dyadic filter tap, retain stable thin loss and near-opaque residual; preserve every other original sample, opacity, depth, IDs and manifest. No inferred light/geometry.",mutates:false,schema:light_space_shadow,run:|_,a|deep::chromatic_light_space_shadow(a)},
        Command{name:"render_verified_chromatic_deep_volume_sequence",description:"Generate reusable native unculled component-associated deep volume EXRs. Uses reviewed camera-space piecewise-constant physical extinction and emission grids. Exact rational voxel boundary traversal, camera-axial Z/ZBack and physical oblique ray lengths; independent general and RGB extinction and signed emission. Native reopened count and sample-word ledgers. Strict calibrated dyadic pinhole and source SHA/clock; no inferred scattering, geometry or flat picture.",mutates:false,schema:chromatic_volume,run:|_,a|deep::chromatic_volume(a)},
        Command{name:"render_verified_chromatic_deep_spatial_coverage_sequence",description:"Resolve actual renderer-native UINT low16 coverage masks on a fixed calibrated 4x4 equal spatial micro-ray grid. For each original micro-ray jointly solve unaveraged native chromatic beauty and absorption-only holdout point/volume records, exact /16 unrounded spatial average and named original optical ledgers. Optional actual registered 4x camera backing multiplied by same-lane residual before average. No guessed alpha/coverage/depth, temporal bins or OVER layer.",mutates:false,schema:chromatic_spatial,run:|_,a|deep::chromatic_spatial_coverage(a)},
        Command{name:"render_verified_chromatic_deep_shutter_sequence",description:"Integrate reviewed original high-rate deep render phases at exact aligned shutter bins. Solve each simultaneous original optical scene only within its own time; exact integer-weighted unrounded light and independent RGB/general-A residuals plus optional original plate ledgers. Moving reviewed opaque background multiplies its own phase transmission before one final rational FLOAT round. No guessed motion, cross-time depth merge or scalar OVER.",mutates:false,schema:chromatic_shutter,run:|_,a|deep::chromatic_shutter_exposure(a)},
        Command{name:"render_verified_chromatic_deep_affine_transport_sequence",description:"Deliver full signed target-basis affine transport from joint original component-associated deep optics. One reviewed linear RGB basis; M diag(T) M inverse, target radiance, separate source residuals and optional direct opaque target-basis finish from unrounded optical expansions. Explicit Bradford only. Not a scalar or per-color alpha picture.",mutates:false,schema:chromatic_affine_shot,run:|_,a|deep::chromatic_affine_transport(a)},
        Command{name:"apply_verified_chromatic_deep_affine_transport_sequence",description:"Apply a sealed native affine optical utility to reviewed opaque target-basis backgrounds. FLOAT radiance and full signed 3x3 coefficients, one final FLOAT round and conservative coefficient-storage error bounds. No claim of original optical rerender or alpha OVER.",mutates:false,schema:apply_chromatic_affine,run:|_,a|deep::apply_chromatic_affine_transport(a)},
        Command{name:"assemble_verified_chromatic_deep_multipart_sequence",description:"Publish verified native original deep parts as a standard named multipart EXR shot, preserving exact compressed payload blocks and ID manifests. Reopen every selected original part independently; strict registration, reviewed SHA256 and atomic no-clobber delivery. No recompression or optical merge.",mutates:false,schema:verified_chromatic_multipart,run:|_,a|deep::assemble_verified_chromatic_multipart_sequence(a)},
        Command{name:"render_verified_chromatic_deep_contribution_sequence",description:"Render joint chromatic deep beauty and absorption-only holdout contributions into a verified multi-plate FLOAT AOV shot. Named additive radiance and four absorbed-coverage ledgers plus full residual transmission, never independent OVER layers. Optional reviewed opaque backing for all frames yields a verified ordinary picture subpackage from the same optical solve.",mutates:false,schema:chromatic_contribution_shot,run:|_,a|deep::chromatic_contribution_sequence(a)},
        Command{name:"render_verified_chromatic_deep_group_sequence",description:"Partition a reviewed joint chromatic deep shot into disjoint artist-named object/material groups. Groups use each plate's complete stable UINT IDManifest tuples, plus exhaustive other. Native additive RGB and four absorbed fractions per group, direct joint RGB and full residual; optional reviewed opaque picture subpackage. No OVER layer, inferred IDs or new light transport.",mutates:false,schema:chromatic_group_shot,run:|_,a|deep::chromatic_group_sequence(a)},
        Command{name:"remap_verified_chromatic_deep_density_sequence",description:"Revise selected original chromatic homogeneous volume density in a verified native deep EXR shot. Recompute per-channel and general extinction and distributed associated emission, preserve untouched samples, depths and identities. Refuse selected point coverage, zero-times-infinite, FLOAT endpoint collapse and overflow; native deep delivery, no flatten.",mutates:false,schema:deep_density_delivery,run:|_,a|deep::remap_chromatic_density_sequence(a)},
        Command{name:"partition_verified_chromatic_deep_depth_sequence",description:"Partition all original registered native component-associated deep samples into 2..8 exhaustive half-open physical depth bands. Preserve original IDs/manifest, sample order and complete uncut native words; clip crossing homogeneous depth intervals and physically scale every color/general opacity and associated original beauty/declared recorded RGB group. Atomic fully reopened native deep band packages, no inferred depth, scalar alpha or universal exact-recombine claim.",mutates:false,schema:chromatic_depth_partition,run:|_,a|deep::partition_chromatic_deep_depth_sequence(a)},
        Command{name:"reweight_verified_chromatic_deep_light_group_sequence",description:"Revise stored additive native FLOAT light-group RGB in reviewed chromatic deep EXR shots. Select original materials by complete IDManifest and preserve component association. Exact original beauty deltas and binary64 group gains round once; untouched object/group words, per-color/general alpha, depth, sample order and native IDManifest remain intact. Complete native verified deep delivery; no new inferred lighting, density changes or flat picture.",mutates:false,schema:chromatic_recorded_light_shot,run:|_,a|deep::reweight_chromatic_light_group_sequence(a)},
        Command{name:"grade_verified_deep_delivery_sequence",description:"Deliver a reviewed shot of native deep EXRs with selected original object radiance graded. Original sample counts/order, depths, all four opacities, complete UINT identities and compressed IDManifest survive exactly. New lossless deep delivery package, not a flat editorial sequence; fully reopened, sealed source rechecks, explicit full-FLOAT RGB and homogeneous component-associated optics.",mutates:false,schema:deep_delivery,run:|_,a|deep::grade_deep_delivery_sequence(a)},
        Command{name:"grade_verified_chromatic_deep_object_sequence",description:"Grade named original deep objects through colored extinction and finish a verified opaque scene-linear shot. All original A/AR/AG/AB and depth records remain in the optical solve. Supply reviewed ordinary opaque backing unless every ray is truly opaque in all four channels; no scalar-alpha or isolated-foreground approximation.",mutates:false,schema:chromatic_object_grade,run:|_,a|deep::grade_chromatic_object_sequence(a)},
        Command{name:"render_verified_deep_object_sequence",description:"Render selected visible original deep-object contributions into a verified scene-linear FLOAT sequence. Associated RGBA comes from original deep sample RGB/opacity and stable standard IDManifest UINT/id2 mappings across all reviewed frames. All original samples participate in optical occlusion; no mixed-beauty RGB mask, object reveal, or independent OVER reconstruction. Exact source SHA/byte counts, rational clock, full origin-zero profile, native reopen, new package only.",mutates:false,schema:object_sequence,run:|_,a|deep::render_verified_object_sequence(a)},
        Command{name:"reweight_deep_light_groups",description:"Adjust reviewed additive native FLOAT deep light-group contributions inside each existing scalar-associated sample. Apply signed HDR beauty deltas with compensated f64, update the selected groups, and retain original opacity, depths, IDs/manifest, sample order and unedited words. Exact source SHA, new native deep output only. Not new lighting or inferred renderer AOV semantics.",mutates:false,schema:light_groups,run:|_,a|deep::reweight_light_groups(a)},
        Command{name:"finish_chromatic_exr_sequence",description:"Finish reviewed component-alpha optical planes to a verified opaque scene-linear FLOAT32 EXR sequence for exact native timeline ingest. Require all four original alphas to be one or explicitly resolve each color against a reviewed ordinary opaque matching backing. Preserve original opaque/clear channel words; no resampling, scalar transparency guess or color conversion. Atomic canonical sequence manifest and provenance, new package only.",mutates:false,schema:chromatic_finish,run:|_,a|deep::finish_chromatic_sequence(a)},
        Command{name:"flatten_deep_chromatic_stack",description:"Solve overlapping registered chromatic deep plates directly in optical depth. Handles homogeneous volumes and simultaneous point samples. Four independent per-component/general alpha sweeps, one tagged FLOAT output, no intermediate scalarization or tidy rounding.",mutates:false,schema:chromatic_stack,run:|_,a|deep::flatten_chromatic_stack(a)},
        Command{name:"merge_deep_chromatic",description:"Depth-sort and preserve every native optical/depth sample of reviewed registered component-associated deep plates. No scalar alpha, density splitting or resampling; refuse ambiguous intersecting intervals, stable simultaneous point ties.",mutates:false,schema:chromatic_merge,run:|_,a|deep::merge_chromatic(a)},
        Command{name:"composite_chromatic_exr",description:"Composite reviewed tagged component-alpha FLOAT plates in explicit front-to-back order. Independent per-color associated OVER and general A, exact matching scene-linear/color/registration metadata and original-byte hashes; native seven-channel output, no scalar conversion.",mutates:false,schema:chromatic_over,run:|_,a|deep::composite_chromatic(a)},
        Command{name:"flatten_deep_chromatic",description:"Composite original deep samples with independently colored transmission. Preserve R/AR, G/AG and B/AB associated optical sweeps and separate general A into a tagged seven-channel FLOAT EXR, not scalar RGBA.",mutates:false,schema:chromatic,run:|_,a|deep::flatten_chromatic(a)},
        Command{name:"flatten_deep_exr",description:"Tidy and composite the depth samples of a deep EXR to an associated float32 RGBA scanline EXR. Retains signed HDR and zero-alpha emission.",mutates:false,schema:obj(one(),&["source_path","path"]),run:|_,a|deep::run(Op::Flatten,a)},
        Command{name:"holdout_deep_exr",description:"Composite a deep beauty through a deep holdout. Matte contributes extinction, not emitted light or beauty alpha; output is flat associated float32 RGBA EXR.",mutates:false,schema:obj(mask,&["source_path","holdout_path","path"]),run:|_,a|deep::run(Op::Holdout,a)},
    ]
}
