fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|x| x == "--list-jlink") {
        anyhow::ensure!(
            args.iter()
                .all(|x| matches!(x.as_str(), "--list-jlink" | "--json")),
            "--list-jlink 仅支持与 --json 配合使用"
        );
        let as_json = args.iter().any(|x| x == "--json");
        let snapshot = croft_cortex_m3_debug::enumerate_jlink_probes()?;
        if as_json {
            println!("{}", serde_json::to_string_pretty(&snapshot.to_json_value())?);
        } else if snapshot.devices.is_empty() {
            println!(
                "未发现 SEGGER J-Link USB 探针 (snapshotId={})",
                snapshot.snapshot_id
            );
        } else {
            println!(
                "发现 {} 台 SEGGER J-Link USB 探针 (snapshotId={}):",
                snapshot.devices.len(),
                snapshot.snapshot_id
            );
            for d in &snapshot.devices {
                println!("  {}", d.display_line());
            }
        }
        return Ok(());
    }
    croft_cortex_m3_debug::serve_stdio()
}
