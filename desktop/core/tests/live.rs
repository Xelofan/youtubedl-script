use std::process::Command;

use ydcore::Manager;

#[test]
#[ignore = "downloads the real yt-dlp binary from GitHub"]
fn installs_and_runs_latest_ytdlp() {
    let root = std::env::temp_dir().join(format!("ydcore-live-{}", std::process::id()));
    let manager = Manager::new(&root);
    let agent = ydcore::agent();

    let mut last_total = None;
    let tag = manager.latest_version(&agent).expect("latest release tag");
    println!("latest tag: {tag}");

    let version = manager
        .install(&agent, &tag, |done, total| {
            last_total = total;
            if done % (8 * 1024 * 1024) < 128 * 1024 {
                println!("  {done} / {total:?}");
            }
        })
        .expect("install yt-dlp");

    assert_eq!(version, tag);
    assert!(last_total.unwrap_or_default() > 1_000_000);
    assert_eq!(manager.installed_version().as_deref(), Some(tag.as_str()));

    let output = Command::new(manager.bin())
        .arg("--version")
        .output()
        .expect("run downloaded yt-dlp");
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), tag);

    let state = manager.read_state();
    assert_eq!(state.version.as_deref(), Some(tag.as_str()));
    assert!(state.checked_at > 0);

    std::fs::remove_dir_all(&root).ok();
}
