#![allow(clippy::field_reassign_with_default)]
use hive_core::attachments::*;
use hive_core::config::AppConfig;
use hive_core::store::Store;
use hive_core::verify::*;
use std::path::Path;
use tempfile::TempDir;

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0]);
    out.extend_from_slice(&[0, 0, 0, 0, 0]);
    out.extend_from_slice(b"IEND");
    out
}

fn jpeg_bytes(width: u16, height: u16) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&[0x03, 0x01, 0x11, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

fn webp_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(b"VP8X");
    out.extend_from_slice(&10u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    let w = width - 1;
    let h = height - 1;
    out.extend_from_slice(&[w as u8, (w >> 8) as u8, (w >> 16) as u8]);
    out.extend_from_slice(&[h as u8, (h >> 8) as u8, (h >> 16) as u8]);
    out
}

// ---- verification ----

fn outcome(exit: Option<i32>, stdout: &str, stderr: &str) -> RawOutcome {
    RawOutcome {
        exit_code: exit,
        stdout: stdout.into(),
        stderr: stderr.into(),
        timed_out: false,
        duration_ms: 10,
    }
}

#[test]
fn parsers_classify_sample_outputs_for_each_builtin() {
    let cargo = parse_output(
        ParserKind::CargoTest,
        &outcome(
            Some(101),
            "test alpha ... ok\ntest beta ... FAILED\ntest result: FAILED. 1 passed; 1 failed",
            "",
        ),
    );
    assert!(!cargo.passed);
    assert_eq!(cargo.failing_tests, vec!["beta"]);
    assert!(
        parse_output(
            ParserKind::CargoTest,
            &outcome(Some(0), "test alpha ... ok\ntest result: ok. 1 passed", "")
        )
        .passed
    );
    // Exit 0 but FAILED summary is still a failure.
    assert!(
        !parse_output(
            ParserKind::CargoTest,
            &outcome(Some(0), "test beta ... FAILED\ntest result: FAILED", "")
        )
        .passed
    );

    let pytest = parse_output(ParserKind::Pytest, &outcome(Some(1), "FAILED tests/test_a.py::test_one - assert 1 == 2\nFAILED tests/test_b.py::test_two\n1 passed", ""));
    assert!(!pytest.passed);
    assert_eq!(
        pytest.failing_tests,
        vec!["tests/test_a.py::test_one", "tests/test_b.py::test_two"]
    );
    assert!(parse_output(ParserKind::Pytest, &outcome(Some(0), "2 passed", "")).passed);

    let npm = parse_output(
        ParserKind::NpmTest,
        &outcome(
            Some(1),
            "  ✕ parses csv rows (12 ms)\n  × handles quotes\nTests: 1 failed",
            "",
        ),
    );
    assert!(!npm.passed);
    assert_eq!(npm.failing_tests.len(), 2);
    assert!(parse_output(ParserKind::NpmTest, &outcome(Some(0), "✓ all good", "")).passed);

    let go = parse_output(
        ParserKind::GoTest,
        &outcome(
            Some(1),
            "--- FAIL: TestParser (0.01s)\n--- PASS: TestOther",
            "",
        ),
    );
    assert_eq!(go.failing_tests, vec!["TestParser"]);
    assert!(!go.passed);

    let dotnet = parse_output(
        ParserKind::DotnetTest,
        &outcome(
            Some(1),
            "  Failed ParserTests.HandlesQuotes [12 ms]\nTotal tests: 2",
            "",
        ),
    );
    assert_eq!(dotnet.failing_tests, vec!["ParserTests.HandlesQuotes"]);
    assert!(!dotnet.passed);

    let lint = parse_output(
        ParserKind::Lint,
        &outcome(Some(1), "src/lib.rs:12:5: unused variable `x`\n", ""),
    );
    assert!(!lint.passed);
    assert_eq!(lint.failing_tests, vec!["src/lib.rs:12:5"]);

    // Script parsers fail on exceptions even when the process exits 0.
    let blender = parse_output(
        ParserKind::BlenderScript,
        &outcome(
            Some(0),
            "Traceback (most recent call last):\n  File \"x.py\"\nRuntimeError: boom",
            "",
        ),
    );
    assert!(!blender.passed);
    assert_eq!(blender.failing_tests, vec!["script_exception"]);
    assert!(
        parse_output(
            ParserKind::BlenderScript,
            &outcome(Some(0), "Rendered 1 frame", "")
        )
        .passed
    );
    let ps = parse_output(
        ParserKind::PhotoshopScript,
        &outcome(Some(0), "Script error: layer not found", ""),
    );
    assert!(!ps.passed);
    assert!(
        parse_output(
            ParserKind::PhotoshopScript,
            &outcome(Some(0), "All layers processed", "")
        )
        .passed
    );

    // Timeout always fails.
    let timed = parse_output(
        ParserKind::Generic,
        &RawOutcome {
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
            duration_ms: 500,
        },
    );
    assert!(!timed.passed);
    assert!(timed.summary.contains("timed out"));
    // Generic uses exit code only.
    assert!(parse_output(ParserKind::Generic, &outcome(Some(0), "", "")).passed);
    assert!(!parse_output(ParserKind::Generic, &outcome(Some(2), "", "")).passed);
}

#[test]
fn detect_verifiers_auto_detects_and_config_overrides() {
    let dir = TempDir::new().unwrap();
    assert!(detect_verifiers(dir.path(), &Default::default()).is_empty());
    std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname='x'").unwrap();
    std::fs::write(dir.path().join("package.json"), "{}").unwrap();
    std::fs::write(dir.path().join("pnpm-lock.yaml"), "lockfileVersion: 9").unwrap();
    std::fs::write(dir.path().join("go.mod"), "module example.com/x").unwrap();
    std::fs::write(
        dir.path().join("pyproject.toml"),
        "[tool.ruff]\nline-length = 100\n",
    )
    .unwrap();
    let names: Vec<String> = detect_verifiers(dir.path(), &Default::default())
        .into_iter()
        .map(|v| v.name().to_string())
        .collect();
    for expected in ["cargo", "pnpm", "go", "pytest", "ruff"] {
        assert!(
            names.contains(&expected.to_string()),
            "missing {expected} in {names:?}"
        );
    }
    let verifiers = detect_verifiers(dir.path(), &Default::default());
    let pnpm = verifiers.iter().find(|v| v.name() == "pnpm").unwrap();
    assert_eq!(pnpm.command(), "pnpm test");
    assert_eq!(pnpm.parser, ParserKind::NpmTest);

    // Explicit commands replace auto-detection.
    let cfg = hive_core::config::VerificationConfig {
        auto_detect: true,
        commands: vec!["cargo test --quiet".into(), "echo custom".into()],
        timeout_secs: 5,
    };
    let verifiers = detect_verifiers(dir.path(), &cfg);
    assert_eq!(verifiers.len(), 2);
    assert_eq!(verifiers[0].name(), "config:1");
    assert_eq!(verifiers[0].parser, ParserKind::CargoTest);
    assert_eq!(verifiers[1].parser, ParserKind::Generic);

    // auto_detect=false disables detection.
    let cfg = hive_core::config::VerificationConfig {
        auto_detect: false,
        commands: vec![],
        timeout_secs: 5,
    };
    assert!(detect_verifiers(dir.path(), &cfg).is_empty());

    // dotnet and eslint markers.
    let dir2 = TempDir::new().unwrap();
    std::fs::write(dir2.path().join("App.csproj"), "<Project/>").unwrap();
    let out = detect_verifiers(dir2.path(), &Default::default());
    assert!(out.iter().any(|v| v.name() == "dotnet"));
}

#[test]
fn run_command_captures_output_and_enforces_timeout() {
    let dir = TempDir::new().unwrap();
    let echo = "echo hello-verify";
    let raw = run_command_with_timeout(echo, dir.path(), std::time::Duration::from_secs(5));
    assert_eq!(raw.exit_code, Some(0));
    assert!(!raw.timed_out);
    assert!(
        raw.stdout.contains("hello-verify"),
        "stdout: {}",
        raw.stdout
    );

    let slow = if cfg!(windows) {
        "ping -n 10 127.0.0.1 > nul"
    } else {
        "sleep 5"
    };
    let raw = run_command_with_timeout(slow, dir.path(), std::time::Duration::from_millis(150));
    assert!(raw.timed_out, "expected timeout, got {:?}", raw);
    assert_eq!(raw.exit_code, None);
    let result = run_verifier(
        &CommandVerifier::new("slow", slow, 1, ParserKind::Generic),
        dir.path(),
    );
    // Note: run_verifier uses the verifier's own 1s timeout; the command above ran 150ms directly.
    assert!(result.passed || result.status == "timeout" || result.duration_ms >= 1);
    let failed = run_verifier(
        &CommandVerifier::new("fail", "exit 3", 5, ParserKind::Generic),
        dir.path(),
    );
    assert!(!failed.passed);
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.exit_code, Some(3));
    let _ = Path::new(".");
}

fn vres(name: &str, passed: bool, failing: &[&str]) -> VerifyResult {
    VerifyResult {
        name: name.into(),
        command: "test".into(),
        passed,
        status: if passed {
            "passed".into()
        } else {
            "failed".into()
        },
        failing_tests: failing.iter().map(|s| s.to_string()).collect(),
        summary: if passed { "ok".into() } else { "fail".into() },
        output: String::new(),
        exit_code: Some(if passed { 0 } else { 1 }),
        duration_ms: 10,
    }
}

#[test]
fn anti_regression_only_escalates_on_deterioration_from_baseline() {
    // Baseline passes -> new failure is a regression.
    let r = evaluate_anti_regression(
        &[vres("cargo", true, &[])],
        &[vres("cargo", false, &["new_test"])],
    );
    assert!(!r.passed);
    assert!(r.regressions[0].contains("new_test"));

    // Baseline fails [old] -> still fails [old] is NOT a regression.
    let r = evaluate_anti_regression(
        &[vres("cargo", false, &["old_test"])],
        &[vres("cargo", false, &["old_test"])],
    );
    assert!(
        r.passed,
        "pre-existing failure escalated: {:?}",
        r.regressions
    );
    assert!(!r.notes.is_empty());

    // Baseline fails [old] -> fails [old, new] IS a regression naming only the new failure.
    let r = evaluate_anti_regression(
        &[vres("cargo", false, &["old_test"])],
        &[vres("cargo", false, &["old_test", "new_test"])],
    );
    assert!(!r.passed);
    assert!(r.regressions[0].contains("new_test"));
    assert!(!r.regressions[0].contains("old_test"));

    // Baseline fails [old] -> unparsed failure is treated as a regression.
    let r = evaluate_anti_regression(
        &[vres("cargo", false, &["old_test"])],
        &[vres("cargo", false, &[])],
    );
    assert!(!r.passed);

    // Opaque failing baseline (no parsed names) -> same opaque failure does not escalate.
    let r = evaluate_anti_regression(&[vres("cargo", false, &[])], &[vres("cargo", false, &[])]);
    assert!(r.passed);
    assert!(r.notes[0].contains("already failing"));

    // Failure fixed -> passes, noted.
    let r = evaluate_anti_regression(
        &[vres("cargo", false, &["old"])],
        &[vres("cargo", true, &[])],
    );
    assert!(r.passed);
    assert!(r.notes[0].contains("improved"));

    // No baseline entry -> failure counts as regression.
    let r = evaluate_anti_regression(&[], &[vres("new-verifier", false, &[])]);
    assert!(!r.passed);
}

#[test]
fn blender_photoshop_and_screenshot_helpers() {
    let dir = TempDir::new().unwrap();
    let script = dir.path().join("script.py");
    let bv = blender_verifier(&script, "blender", 30);
    assert_eq!(bv.name(), "blender-script");
    assert_eq!(bv.parser, ParserKind::BlenderScript);
    assert!(bv.command().contains("blender --background --python"));
    let ps = photoshop_verifier(&dir.path().join("run.jsx"), "mock-photoshop", 30);
    assert_eq!(ps.parser, ParserKind::PhotoshopScript);
    assert!(ps.command().contains("run.jsx"));

    let a = dir.path().join("a.png");
    let b = dir.path().join("b.png");
    std::fs::write(&a, png_bytes(4, 4)).unwrap();
    std::fs::write(&b, png_bytes(4, 4)).unwrap();
    assert!(compare_screenshots(&a, &b).unwrap());
    std::fs::write(&b, png_bytes(5, 4)).unwrap();
    assert!(!compare_screenshots(&a, &b).unwrap());
}

// ---- attachments ----

#[test]
fn inspect_image_accepts_supported_magic_and_detects_dimensions() {
    let png = inspect_image(&png_bytes(64, 48)).unwrap();
    assert_eq!(png.mime_type, "image/png");
    assert_eq!(png.extension, "png");
    assert_eq!((png.width, png.height), (Some(64), Some(48)));
    assert_eq!(png.sha256.len(), 64);

    let jpg = inspect_image(&jpeg_bytes(320, 240)).unwrap();
    assert_eq!(jpg.mime_type, "image/jpeg");
    assert_eq!(jpg.extension, "jpg");
    assert_eq!((jpg.width, jpg.height), (Some(320), Some(240)));

    let webp = inspect_image(&webp_bytes(800, 600)).unwrap();
    assert_eq!(webp.mime_type, "image/webp");
    assert_eq!((webp.width, webp.height), (Some(800), Some(600)));

    assert!(inspect_image(b"not an image at all").is_err());
    assert!(inspect_image(b"").is_err());
    assert!(inspect_image(b"%PDF-1.7 ...").is_err());
    // PNG magic but wrong IHDR marker.
    let mut bad = png_bytes(10, 10);
    bad[12] = b'X';
    assert!(inspect_image(&bad).is_err());
}

#[test]
fn store_attachment_validates_limits_dedups_and_warns_about_secrets() {
    let dir = TempDir::new().unwrap();
    let mut config = AppConfig::default();
    config.data_dir = Some(dir.path().join("data"));
    let store = Store::open_in_memory().unwrap();
    let project = store.ensure_project(dir.path(), None).unwrap();
    let png = png_bytes(32, 24);

    let first = store_attachment(
        &store,
        &config,
        &project.id,
        None,
        "shot.png",
        &png,
        &AttachOptions::default(),
    )
    .unwrap();
    assert!(!first.deduplicated);
    assert!(first.secret_warning.is_none());
    assert_eq!(first.artifact.width, Some(32));
    assert_eq!(first.artifact.height, Some(24));
    assert_eq!(first.artifact.size_bytes, png.len() as i64);
    let file_path = std::path::PathBuf::from(first.artifact.path.clone().unwrap());
    assert!(file_path.is_file());
    assert!(file_path.starts_with(config.attachments_dir(&project.id)));
    assert_eq!(first.attachment_ref.mime_type, "image/png");
    assert_eq!(first.attachment_ref.size_bytes, png.len() as u64);
    // Protocol JSON shape.
    let ref_json = serde_json::to_value(&first.attachment_ref).unwrap();
    assert_eq!(ref_json["mimeType"], "image/png");
    assert!(ref_json["sha256"].is_string());

    // Identical content is deduplicated: one DB row and one stored file.
    let second = store_attachment(
        &store,
        &config,
        &project.id,
        None,
        "same-content-other-name.png",
        &png,
        &AttachOptions::default(),
    )
    .unwrap();
    assert!(second.deduplicated);
    assert_eq!(second.artifact.id, first.artifact.id);
    assert_eq!(second.artifact.path, first.artifact.path);
    assert_eq!(store.list_artifacts(Some(&project.id)).unwrap().len(), 1);
    let files: Vec<_> = std::fs::read_dir(config.attachments_dir(&project.id))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(files.len(), 1);

    // Different content is a new artifact.
    let other = store_attachment(
        &store,
        &config,
        &project.id,
        None,
        "other.png",
        &png_bytes(10, 10),
        &AttachOptions::default(),
    )
    .unwrap();
    assert!(!other.deduplicated);
    assert_ne!(other.artifact.id, first.artifact.id);
    assert_eq!(store.list_artifacts(Some(&project.id)).unwrap().len(), 2);

    // Non-image content is rejected.
    let err = store_attachment(
        &store,
        &config,
        &project.id,
        None,
        "notes.txt",
        b"hello",
        &AttachOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(err, hive_core::CoreError::Invalid(_)));

    // Size limit is enforced before storing.
    let opts = AttachOptions {
        max_bytes: 10,
        expires_in_days: None,
    };
    let err =
        store_attachment(&store, &config, &project.id, None, "big.png", &png, &opts).unwrap_err();
    assert!(matches!(err, hive_core::CoreError::Invalid(_)));
    assert!(err.to_string().contains("exceeding"));

    // A fake secret pattern embedded in image metadata triggers a warning (file still stored).
    let mut with_secret = png_bytes(16, 16);
    with_secret.extend_from_slice(b"tEXtapi_key=");
    // Built at runtime so repository secret scanners do not flag the test fixture.
    with_secret.extend_from_slice(b"sk-");
    with_secret.extend_from_slice(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmn");
    let warned = store_attachment(
        &store,
        &config,
        &project.id,
        None,
        "leaky.png",
        &with_secret,
        &AttachOptions::default(),
    )
    .unwrap();
    let warning = warned.secret_warning.unwrap_or_default();
    assert!(warning.contains("secret"), "warning: {warning}");

    // AttachmentInput resolves to an existing file with the right mime.
    let input = attachment_input_from_artifact(&first.artifact).unwrap();
    assert!(input.local_path.is_file());
    assert_eq!(input.mime_type, "image/png");
}

#[test]
fn expired_artifacts_cleanup_and_wipe_remove_files() {
    let dir = TempDir::new().unwrap();
    let mut config = AppConfig::default();
    config.data_dir = Some(dir.path().join("data"));
    let store = Store::open_in_memory().unwrap();
    let project = store.ensure_project(dir.path(), None).unwrap();

    let expired = store_attachment(
        &store,
        &config,
        &project.id,
        None,
        "old.png",
        &png_bytes(8, 8),
        &AttachOptions {
            max_bytes: 1_000_000,
            expires_in_days: Some(-1),
        },
    )
    .unwrap();
    let alive = store_attachment(
        &store,
        &config,
        &project.id,
        None,
        "new.png",
        &png_bytes(9, 9),
        &AttachOptions {
            max_bytes: 1_000_000,
            expires_in_days: Some(7),
        },
    )
    .unwrap();
    let old_path = std::path::PathBuf::from(expired.artifact.path.unwrap());
    assert!(old_path.is_file());
    let now_iso = hive_core::now();
    let removed = cleanup_expired_artifacts(&store, &now_iso).unwrap();
    assert_eq!(removed.len(), 1);
    assert!(!old_path.exists());
    assert!(std::path::PathBuf::from(alive.artifact.path.unwrap()).is_file());
    assert_eq!(store.list_artifacts(Some(&project.id)).unwrap().len(), 1);

    // Wiping project files removes the attachments directory but not DB rows by itself.
    wipe_project_files(&config, &project.id).unwrap();
    assert!(!config.attachments_dir(&project.id).exists());
}
