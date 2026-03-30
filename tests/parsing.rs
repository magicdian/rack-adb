use radb::adb_shim::{filter_devices_output, rewrite_args_for_alias};
use radb::config::{DeviceProfile, RadbConfig};
use radb::discovery::{build_discovered_profiles, parse_devices_output, parse_forward_output};
use radb::shell::activation_snippet;
use radb::transport::{ForwardRuntime, ResolvedTransport};

#[test]
fn fixture_config_parses() {
    let raw = include_str!("fixtures/radb_config.toml");
    let cfg: RadbConfig = toml::from_str(raw).expect("config parse");
    cfg.validate().expect("config validate");
    assert_eq!(cfg.profiles.len(), 3);
}

#[test]
fn fixture_adb_outputs_resolve_profiles() {
    let devices = parse_devices_output(include_str!("fixtures/adb_devices_l.txt"));
    let forwards = parse_forward_output(include_str!("fixtures/adb_forward_list.txt"));
    let discovered = build_discovered_profiles(&devices, &forwards);
    assert_eq!(discovered.len(), 3);
    assert!(
        discovered
            .iter()
            .any(|entry| matches!(entry.profile, DeviceProfile::TcpForward { .. }))
    );
}

#[test]
fn shim_injects_target_and_filters_devices() {
    let rewritten = rewrite_args_for_alias(&["shell".into()], "R3CT30XXXX");
    assert_eq!(rewritten, vec!["-s", "R3CT30XXXX", "shell"]);

    let filtered = filter_devices_output(include_str!("fixtures/adb_devices_l.txt"), "R3CT30XXXX");
    assert!(filtered.contains("R3CT30XXXX"));
    assert!(!filtered.contains("192.168.10.23:5555"));
}

#[test]
fn shell_activation_snippet_contains_runtime_exports() {
    let transport = ResolvedTransport {
        alias: "forward_dev".to_string(),
        kind: "tcp-forward".to_string(),
        resolved_target: "127.0.0.1:6100".to_string(),
        forward: Some(ForwardRuntime {
            key: "runtime-key".to_string(),
            upstream_target: "R3CT30XXXX".to_string(),
            remote_port: 5555,
            local_port: 6100,
        }),
    };
    let snippet = activation_snippet(&transport);
    assert!(snippet.contains("RADB_ACTIVE_ALIAS"));
    assert!(snippet.contains("RADB_FORWARD_UPSTREAM"));
}
