use super::super::source;
use super::*;
use std::path::Path;

fn original(root: &Path, variant: &str) -> BTreeMap<String, String> {
    let names = match variant {
        "verify-scratch" => vec!["src/lib.rs", "src/core/verify.rs"],
        "stream-core" => vec!["src/lib.rs", "src/core/stream.rs", "src/core/verify.rs"],
        _ => [
            "src/lib.rs",
            "src/matrix.rs",
            "src/core/reconstruct.rs",
            "src/galois_8/policy.rs",
        ]
        .into_iter()
        .chain([dynamic::DECODE_MATRIX_SOURCE])
        .chain(super::super::leopard::FILES)
        .collect(),
    };
    names
        .into_iter()
        .map(|n| (n.into(), super::super::source::read(root.join(n)).unwrap()))
        .collect()
}

#[test]
fn complete_plans_bind_generated_bytes_and_every_written_member() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for (variant, expected) in [
        (
            "verify-scratch",
            "1001cdf745643c0f33d42299d5b5ff8aba4fa8ec91fb6b50c09e8450a08b57b2",
        ),
        (
            "stream-core",
            "8333369271269fbfbd8759e213a9656db6542d970801e89d891afa42fa2a0a12",
        ),
        (
            // Current production source, including bounded caches and parallel workspaces.
            "dynamic",
            "5f19d707b00a264af3ada648bdc974cefe57ecd8dc0253c4872beefdfd8f7f84",
        ),
    ] {
        let original = original(root, variant);
        let request = json!({"variant":variant,"original":original,"tool":root});
        let plan = serde_json::from_value::<Request>(request.clone())
            .unwrap()
            .execute()
            .unwrap();
        let files: BTreeMap<String, String> =
            serde_json::from_value(plan["files"].clone()).unwrap();
        let bytes: Vec<_> = files
            .iter()
            .flat_map(|(n, s)| n.bytes().chain([0]).chain(s.bytes()))
            .collect();
        assert_eq!(digest(&bytes), expected, "{variant}");
        assert_eq!(plan["bindings"].as_object().unwrap().len(), files.len());
        for (name, text) in &files {
            assert_eq!(
                plan["bindings"][name]["diagnostic_sha256"],
                digest(text.as_bytes())
            );
            assert_eq!(
                plan["bindings"][name]["original_sha256"],
                json!(original.get(name).map(|s| digest(s.as_bytes())))
            );
        }
        for output in ["files", "bindings"] {
            let mut request = request.clone();
            request["output"] = json!(output);
            assert_eq!(
                serde_json::from_value::<Request>(request)
                    .unwrap()
                    .execute()
                    .unwrap(),
                plan[output]
            );
        }
    }
}

#[test]
fn matrix_observer_accepts_one_known_scratch_shape_and_rejects_ambiguity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let current = std::fs::read_to_string(root.join("src/matrix.rs")).unwrap();
    let direct = "        let mut work = Self::new(row_count, col_count * 2);";
    let legacy = "        let mut work = self.augment(&Self::identity(row_count))?;";
    assert_eq!(current.matches(direct).count(), 1);
    assert!(super::super::dynamic::matrix(&current).is_ok());
    assert!(super::super::dynamic::matrix(&current.replace(direct, legacy)).is_ok());
    assert!(
        super::super::dynamic::matrix(
            &current.replace(direct, "        let mut work = unknown();")
        )
        .is_err()
    );
    assert!(
        super::super::dynamic::matrix(&current.replace(direct, &format!("{direct}\n{legacy}")))
            .is_err()
    );
}

#[test]
fn compact_observer_binds_actual_stores_and_requires_its_original_member() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut original = original(root, "dynamic");
    let plan = Request {
        variant: Variant::Dynamic,
        original: original.clone(),
        tool: root.into(),
        output: Output::Plan,
    }
    .execute()
    .unwrap();
    let name = dynamic::DECODE_MATRIX_SOURCE;
    let generated = plan["files"][name].as_str().unwrap();
    assert!(generated.contains("matrix.coefficients.as_ptr(),matrix.coefficients.len()"));
    assert!(generated.contains("matrix.missing.as_ptr(),matrix.missing.len()"));
    assert!(generated.contains("Self::Dense(matrix) => matrix.__rse_buffer_view(stage)"));
    assert_eq!(
        plan["bindings"][name]["original_sha256"],
        digest(original[name].as_bytes())
    );

    original.remove(name);
    assert!(
        Request {
            variant: Variant::Dynamic,
            original,
            tool: root.into(),
            output: Output::Plan,
        }
        .execute()
        .is_err()
    );

    let current = source::read(root.join("src/core/reconstruct.rs")).unwrap();
    let unknown = current.replace(
        "Result<DecodeMatrix<F>, Error>",
        "Result<UnknownInverse<F>, Error>",
    );
    assert!(dynamic::decode(&unknown).is_err());
}

#[test]
fn missing_inputs_changed_anchors_and_unknown_modes_refuse_before_mutation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut request =
        json!({"variant":"verify-scratch","original":original(root,"verify-scratch"),"tool":root});
    request["original"]["src/core/verify.rs"] = json!("changed source");
    assert!(
        serde_json::from_value::<Request>(request.clone())
            .unwrap()
            .execute()
            .is_err()
    );
    request["original"]
        .as_object_mut()
        .unwrap()
        .remove("src/lib.rs");
    assert!(
        serde_json::from_value::<Request>(request.clone())
            .unwrap()
            .execute()
            .is_err()
    );
    request["output"] = json!("unknown");
    assert!(serde_json::from_value::<Request>(request.clone()).is_err());
    request.as_object_mut().unwrap().remove("output");
    request["variant"] = json!("unknown");
    assert!(serde_json::from_value::<Request>(request).is_err());
}

#[test]
fn sampler_adapters_preserve_operation_statements_and_reject_unknown_layouts() {
    use super::super::{sampler, source};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for (file, name, count) in [
        ("benchmark_small_files.rs", "fn run_operation", 11),
        ("benchmark_stream_paths.rs", "fn run_stream_operation", 3),
    ] {
        let original = source::read(root.join("tests").join(file)).unwrap();
        let adapted = sampler::exclude_setup(&original, name, count).unwrap();
        assert_eq!(
            adapted.matches("measured += start.elapsed();").count(),
            count
        );
        assert!(sampler::exclude_setup(&original, name, count + 1).is_err());
    }
    let original = source::read(root.join("tests/benchmark_stream_paths.rs")).unwrap();
    let adapted = sampler::reserve_outputs(&original).unwrap();
    assert_ne!(adapted, original);
    assert_eq!(
        adapted.replace(
            "let mut writers = reserved_stream_outputs(case.parity_shards, case.shard_size);",
            "let mut writers = vec![Vec::with_capacity(case.shard_size); case.parity_shards];"
        ),
        original
    );
    assert!(sampler::reserve_outputs(&adapted).is_err());
}

#[test]
fn observer_source_adapters_leave_other_apis_initialization_and_publication_unchanged() {
    use super::super::source;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let original = source::read(root.join("src/core/verify.rs")).unwrap();
    let changed = stream::verify(&original).unwrap();
    let marker = "    /// Verify using a pre-allocated";
    assert_eq!(
        original.split_once(marker).unwrap().1,
        changed.split_once(marker).unwrap().1
    );
    assert!(changed.contains("rse_probe.verified(valid)"));
    assert!(changed.contains("Guard::new(scratch_len)"));
    assert!(changed.contains("let rse_result = if slice_len > CODE_SLICE_MIN_CHUNK_BYTES"));
    let parallel = stream::verify_par(&original).unwrap();
    assert!(parallel.contains("let rse_result = if let Some(decision) = matrix_decision"));
    assert!(stream::verify_par(&parallel).is_err());
    assert!(stream::verify(&changed).is_err());
    assert!(
        stream::verify(
            &original.replace("scratch.resize(scratch_len, F::zero());", "unexpected();")
        )
        .is_err()
    );
    let original = source::read(root.join("src/core/stream.rs")).unwrap();
    let changed = stream::patch(&original).unwrap();
    assert!(!original.contains("rse_probe"));
    assert!(changed.contains("rse_probe") && changed.contains("StreamReconstructPlan::new"));
    assert!(stream::patch(&original.replace("pub fn encode_stream(", "pub fn renamed(")).is_err());
    assert!(stream::patch(&changed).is_err());
    let original = source::read(root.join("src/matrix.rs")).unwrap();
    let changed = original.replace(
        "let mut work = Self::new(row_count, col_count * 2);",
        "let mut work = unknown();",
    );
    assert_ne!(
        changed, original,
        "the negative control must change the initializer"
    );
    assert!(dynamic::matrix(&changed).is_err());
    assert_eq!(original, source::read(root.join("src/matrix.rs")).unwrap());
    let original = source::read(root.join("src/core/reconstruct.rs")).unwrap();
    let changed = dynamic::decode(&original).unwrap();
    for marker in ["destination.copy_from_slice(bytes);", "get_or_initialize("] {
        assert!(original.contains(marker));
        assert_eq!(
            original.matches(marker).count(),
            changed.matches(marker).count()
        );
    }
    assert!(changed.contains("Region::new(\"decode\")"));
    assert!(!original.contains(dynamic::MODULE));
    assert!(changed.contains("selected.__rse_buffer_view(\"decode_submatrix\")"));
    assert!(!changed.contains("sub_matrix.__rse_buffer_view"));
    let restored = changed
        .split_inclusive('\n')
        .filter(|line| !line.contains("__rse_buffer_view") && !line.contains(dynamic::MODULE))
        .collect::<String>();
    assert_eq!(
        restored, original,
        "observer must preserve every production statement"
    );
    let current = "selected\n            .invert()";
    let changed = original.replace(current, "selected\n            .other()");
    assert_ne!(
        changed, original,
        "negative control must change the inversion"
    );
    assert!(dynamic::decode(&changed).is_err());
    let legacy = original.replace(current, "selected.invert()");
    assert!(dynamic::decode(&legacy).is_ok());
    assert!(dynamic::decode(&legacy.replace("selected.invert()", "selected.other()")).is_err());
}

#[test]
fn native_observers_share_the_existing_bounded_procfs_helpers() {
    use super::super::source;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let engine = source::read(root.join("scripts/release-sampling/engine.rs")).unwrap();
    let native = templates::native("verify", root).unwrap();
    for name in ["fn read_bounded", "fn process_faults"] {
        assert!(native.contains(source::block(&engine, name).unwrap()));
    }
    let faults = source::read(root.join("scripts/diagnostics/stream_core.rs")).unwrap();
    let native = templates::native("dynamic", root).unwrap();
    assert!(native.contains(source::block(&faults, "fn faults()").unwrap()));
    assert!(!native.contains("process_faults()"));
    assert!(native.contains("process_faults(read_bounded("));
}

#[test]
fn generated_workers_keep_setup_and_owned_metadata_outside_measured_work() {
    use super::super::{sampler, source};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let rendered = sampler::render(root, root).unwrap();
    for profile in ["small_file", "stream"] {
        let kernel = source::block(
            &rendered[&format!("{profile}.rs")],
            "fn execute_release_kernel",
        )
        .unwrap();
        for setup in [
            "ReedSolomon::new",
            "make_full_shards",
            "make_data_shards",
            "make_encoded_shards",
        ] {
            assert!(!kernel.contains(setup));
        }
        assert!(kernel.contains(".cloned()"));
    }
    assert!(rendered["small_file.rs"].contains("Vec<Option<Vec<u8>>>"));
    assert!(
        rendered["stream.rs"]
            .contains("reserved_stream_outputs(case.parity_shards, case.shard_size)")
    );
    let result = source::block(
        &rendered["hotspot.rs"],
        "struct ReconstructionHotspotBenchResult",
    )
    .unwrap();
    assert!(!result.contains(": String,"));
    assert_eq!(result.matches("super::pattern::ShardPattern").count(), 2);
    let pattern = source::block(&rendered["hotspot.rs"], "fn shard_index_pattern").unwrap();
    assert!(!pattern.contains("format!") && !pattern.contains("Vec::"));
    assert!(rendered["root.rs"].contains("mod pattern;"));
    assert_eq!(
        crate::sampling_contract::protocol_value()["result_metadata_policy"],
        "bounded-inline-hotspot-patterns-deferred-formatting"
    );
}

#[test]
fn leopard_observer_instruments_the_validated_heap_staging_helper() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let original = source::read(root.join("src/core/reconstruct.rs")).unwrap();
    let observed = dynamic::decode(&original).unwrap();
    let staged = observed
        .split_once("    fn reconstruct_leopard_staged<")
        .unwrap()
        .1
        .split_once("    fn reconstruct_leopard_small<")
        .unwrap()
        .0;
    assert!(staged.contains("span(\"leopard_decoded\",\"prepared\",*index,bytes.as_ptr()"));
    assert!(staged.contains("span(\"leopard_decoded\",\"decoded\",*index,bytes.as_ptr()"));
    assert!(staged.contains("recovered_indices.iter().zip(recovered.chunks_exact(shard_len))"));
}

#[test]
fn cache_observer_preserves_all_known_lookup_bodies() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let original = source::read(root.join("src/core/reconstruct.rs")).unwrap();
    let current = "            if let Some(entry) = self\n                .data_decode_matrix_cache\n                .get_hashed(hash, cache_erasures)\n            {";
    assert_eq!(original.matches(current).count(), 1);
    for lookup in [
        current,
        "            if let Some(entry) = cache.get(invalid_indices) {",
        "            if let Some(entry) = cache.get(cache_erasures) {",
    ] {
        let source = original.replace(current, lookup);
        let observed = dynamic::decode(&source).unwrap();
        let restored = observed
            .split_inclusive('\n')
            .filter(|line| !line.contains("__rse_buffer_view") && !line.contains(dynamic::MODULE))
            .collect::<String>();
        assert_eq!(restored, source, "{lookup} production body changed");
    }
}

#[test]
fn cache_observer_refuses_unknown_or_ambiguous_lookups() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let original = source::read(root.join("src/core/reconstruct.rs")).unwrap();
    let changed = original.replace(
        ".get_hashed(hash, cache_erasures)",
        ".get_prepared(hash, cache_erasures)",
    );
    assert_ne!(changed, original);
    assert!(dynamic::decode(&changed).is_err());
    let marker = "                .get_hashed(hash, cache_erasures)\n            {";
    let ambiguous = original.replace(
        marker,
        &format!("{marker}\n            if let Some(entry) = cache.get(invalid_indices) {{}}"),
    );
    assert!(dynamic::decode(&ambiguous).is_err());
}

#[test]
fn stream_reconstruction_anchors_accept_both_shapes_and_reject_ambiguity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let original = source::read(root.join("src/core/stream.rs")).unwrap();
    let [legacy, retained] = stream::RECONSTRUCT_BLOCK_CALLS;
    assert_eq!(original.matches(retained).count(), 1);
    for call in [legacy, retained] {
        assert!(stream::patch(&original.replace(retained, call)).is_ok());
    }
    let ambiguous = original.replace(retained, &format!("{retained}\n{legacy}"));
    assert!(stream::patch(&ambiguous).is_err());
    assert!(stream::patch(&original.replace(retained, "            unexpected();")).is_err());
}
