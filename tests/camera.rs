use std::path::Path;

use govee_ctl::camera::{Camera, redact, resolve_path};

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("govee-ctl-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn redact_hides_credentials() {
    assert_eq!(
        redact("rtsp://me:s3cr@t@10.0.0.5:554/stream1"),
        "rtsp://***@10.0.0.5:554/stream1"
    );
    assert_eq!(
        redact("a rtsp://u:p@h/s1 and rtsp://u:p@h/s2."),
        "a rtsp://***@h/s1 and rtsp://***@h/s2."
    );
    assert_eq!(redact("rtsp://host/stream1"), "rtsp://host/stream1");
    assert_eq!(redact("no url"), "no url");
}

#[test]
fn camera_file_loads_and_debug_is_redacted() {
    let dir = temp_dir("cam");
    let good = dir.join("camera.yaml");
    std::fs::write(&good, "rtsp_url: rtsp://me:secret@10.0.0.5:554/stream1\n").unwrap();
    let cam = Camera::load(&good).unwrap();
    assert_eq!(cam.rtsp_url, "rtsp://me:secret@10.0.0.5:554/stream1");
    assert!(!format!("{cam:?}").contains("secret"));

    let bad = dir.join("bad.yaml");
    std::fs::write(&bad, "rtsp_url: http://10.0.0.5/\n").unwrap();
    let err = Camera::load(&bad).unwrap_err().to_string();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(err.contains("must start with rtsp://"), "{err}");
}

#[test]
fn snapshot_error_hides_credentials() {
    // Nothing listens on port 1, so ffmpeg fails fast.
    let cam = Camera {
        rtsp_url: "rtsp://me:secret@127.0.0.1:1/stream1".into(),
    };
    let dir = temp_dir("snap");
    let err = cam.snapshot(&dir.join("out.jpg")).unwrap_err().to_string();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(
        err.starts_with("ffmpeg failed for rtsp://***@127.0.0.1:1/stream1"),
        "{err}"
    );
    assert!(!err.contains("secret"), "{err}");
}

#[test]
fn camera_paths_resolve() {
    let home = std::env::var("HOME").unwrap();
    let base = Path::new("/etc/govee");
    assert_eq!(
        resolve_path(Path::new("~/.config/govee/camera.yaml"), base),
        Path::new(&home).join(".config/govee/camera.yaml")
    );
    assert_eq!(
        resolve_path(Path::new("camera.yaml"), base),
        base.join("camera.yaml")
    );
    assert_eq!(
        resolve_path(Path::new("/abs/camera.yaml"), base),
        Path::new("/abs/camera.yaml")
    );
}
